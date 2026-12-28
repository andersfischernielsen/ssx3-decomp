//! `movenode` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-movenode-1`): the move-node modifier accessors, the modifier-block
//! forwarders/queries, the allocation/construction helpers and the overlap-system update.
//!
//! The words the update and the drawing share and the modifier block are typed (`mod_state`). The
//! rest of the move node, the block's first node/implementation and the modifier objects stay in
//! guest RAM at their real layout and are reached through the named offsets below. Calls into code that is still register-level stay `call_full` calls by address with
//! whole 64-bit argument lanes (same-unit calls included), so the call logs match the generated
//! bodies'. Whole incoming argument lanes the old bodies forward unchanged are passed on; the
//! v-table delta is sign-extended and added in the low 32 bits at every virtual call.
//!
//! Floats: `ModObj_v41` performs the two PS2 float operations (`cvt.s.w` of the global frame
//! delta word, `mul.s` with the incoming `f12`, `cvt.w.s` truncation) through [`FpuF32`] and
//! stores the resulting integer word. `ModObj_AddMagnetModifier` saves/restores the incoming
//! float argument bits around its allocation call. `ModObj_v50` computes the two box corners
//! with VU `vsub`/`vadd` lane order on [`Vec4`] and publishes the final VF3/VF4/VF5 values.
//!
//! Typed state (area `ob`, list O4-4): `ModObj_v50` reads the old box `GetTransformBounds`
//! answers through `read_box` (the transform modifiers' `tBoundBox` parts, `obj_node::BoundBox`).
//!
//! Accepted Rule 4 bridge: `ModObj_v50` builds its `0x40`-byte box/old-box scratch at the old
//! frame's window in a Rust scratch frame and lends it to the `ModifierBlock_SetTransformBounds`
//! and `SpatialHash_Update` calls (typed-owned, read-only for both callees). The minimum box is
//! the full VU0 `vsub` corner; the re-read v-table word after the first corner call only selects
//! the second slot (it does not overwrite the box's high quadword).
//!
//! `ModObj_Render` (0x0035_6298) is typed over three lent stack buffers (accepted Rule 4 bridge,
//! `with_frame`): the graphics manager's slot-43 virtual (`[lw(gfx+0x10d8)+0x158]`) writes the
//! 0x40-byte view matrix through its hidden `a0` out pointer and that same buffer is handed on as
//! `a3` of the cull call at slot 93 (`[..+0x2ec]`); the box minimum/maximum quads the body fills
//! for the cull call; and the matrix `UvScroll_GetMatrix` writes through `a1` (its returned
//! pointer is passed on to the draw call). All callees are virtual slots of unknown class or
//! register-level code, so the buffers stay guest scratch until those callees have owned cores.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the accepted box scratch), stale incoming argument registers for callees that ignore them,
//! incidental `v0` leftovers on early/skip paths of void functions, and register scratch left
//! by the VU0 corner arithmetic (the VF values are published). Kernel services: none.

use crate::abi::{arg64, farg, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{BLOCK_RAILS, node_instance, read_box};
use ssx3_game_base::world::{current_cache, instance_loaded};
use ssx3_game_intersect::mod_state::{ModPart, ModifierBlock, block_of, tex_flip_of, transform_of};
use ssx3_game_intersect::transform_modifiers::MultiSplineModifier;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const MOD_OBJ_CREATE_MODIFIER_BLOCK: u32 = 0x0035_5468;
const MOD_OBJ_SET_TRANSFORM_MODIFIER: u32 = 0x0035_54b0;
const MOD_OBJ_SET_TEX_FLIP_MODIFIER: u32 = 0x0035_55a8;
const MOD_OBJ_SET_BOOST_MODIFIER: u32 = 0x0035_5600;
const MODIFIER_BLOCK_FREE_TEX_FLIP: u32 = 0x0035_3150;
const MODIFIER_BLOCK_FREE_BOOST: u32 = 0x0035_3188;
const RAIL_MODIFIER_LIST_PUSH_FRONT: u32 = 0x0035_b670;
const POSITION_MODIFIER_CTOR: u32 = 0x0035_6eb8;
const PARENT_MODIFIER_CTOR: u32 = 0x0035_7038;
const MAGNET_MODIFIER_CTOR: u32 = 0x0035_72e0;
const AVA_SPLINE_MODIFIER_CTOR: u32 = 0x0035_7750;
const TEX_FLIP_MODIFIER_CTOR: u32 = 0x0035_f0b8;
const BOOST_MODIFIER_CTOR: u32 = 0x0034_2768;
const ROLLER_MODIFIER_CTOR: u32 = 0x0035_da70;
const MODIFIER_BLOCK_FORWARD_V43: u32 = 0x0035_3020;
const MODIFIER_BLOCK_FORWARD_V42: u32 = 0x0035_3098;
const MULTI_SPLINE_MODIFIER_ADD_REF: u32 = 0x0035_aad0;
const MODIFIER_BLOCK_RENDER: u32 = 0x0035_2dd0;
const WORLD_IS_OCCLUDED: u32 = 0x002d_2058;
const UV_SCROLL_GET_MATRIX: u32 = 0x0035_fc20;
const MODIFIER_BLOCK_GET_TRANSFORM_BOUNDS: u32 = 0x0035_2b88;
const MODIFIER_BLOCK_GET_TRANSFORM_RADIUS: u32 = 0x0035_2bf8;
const MODIFIER_BLOCK_SET_TRANSFORM_BOUNDS: u32 = 0x0035_2bc0;
const WORLD_GET_NASH: u32 = 0x002d_1be0;
const SPATIAL_HASH_UPDATE: u32 = 0x0032_91e0;
const MOD_OBJ_CALL_SLOT7: u32 = 0x002d_1b30;
const MOD_OBJ_RUN_SCRIPT_EVENT: u32 = 0x0034_fe00;

// --- Object / v-table layout and constants. ----------------------------------------------------

const OBJ_VTABLE: u32 = 0x0c;
#[cfg(test)]
const OBJ_INSTANCE: u32 = 0x18;

/// `gp + 0x2a90`: the graphics manager (its camera vtable pointer is at `+0x10d8`).
const GP_GFX_MAN: u32 = 0x2a90;
const GFX_CAMERA_VTABLE: u32 = 0x10d8;
/// Camera-vtable slots: cull-test `this` delta and function (0x2e8/0x2ec), the view-vector
/// getter (0x158) and the draw (0x2f8).
const CAM_TEST_DELTA: u32 = 0x2e8;
const CAM_TEST_FN: u32 = 0x2ec;
const CAM_VIEW_SLOT: u32 = 0x158;
const CAM_DRAW_SLOT: u32 = 0x2f8;
/// Object-vtable slots `ModObj_Render` calls.
const SLOT_OWN_BOUNDS: u32 = 0x160;
const SLOT_GET_BOUNDS: u32 = 0x168;
const SLOT_HAS_OWN_MATRIX: u32 = 0xd0;
const SLOT_GET_OWN_MATRIX: u32 = 0xd8;
const SLOT_GET_MATRIX: u32 = 0xc0;
/// The block implementation's kind slot (answer 7 marks the 0x2000 draw flag).
const SLOT_IMPL_KIND: u32 = 0xd0;
/// Model fields: flags, layer/pass bytes, bounding box, occlusion box and default extra part.
const MODEL_FLAGS: u32 = 0x08;
const MODEL_BOX: u32 = 0x60;
const MODEL_OCCLUDER: u32 = 0x50;
const MODEL_EXTRA: u32 = 0x94;
/// `0x4ff1a0`: the identity matrix handed to the draw when the object has its own matrix.
const IDENTITY_MATRIX: u64 = 0x004f_f1a0;
const FLOAT_ONE: u32 = 0x3f80_0000;
const POSITION_CORNER: u32 = 0x30;

const SLOT_V14_DELTA: u32 = 0x40;
const SLOT_V39_DELTA: u32 = 0xa8;
const SLOT_V40_FIRST_DELTA: u32 = 0x50;
const SLOT_V40_SECOND_DELTA: u32 = 0x48;
const SLOT_V40_SECOND_FN: u32 = 0x4c;
const SLOT_NODE_DELTA: u32 = 0xd0;
const SLOT_POS_DELTA: u32 = 0xc0;

const GP_FRAME_DELTA_PTR: u32 = 0x2a74;
const FRAME_DELTA: u32 = 0x10;
const GP_AVA_SPLINE_ACTIVE: u32 = 0x9d4;

const ALLOC_NAME_POSITION: u64 = 0x0048_e8f0;
const ALLOC_NAME_PARENT: u64 = 0x0048_e8e0;
const ALLOC_NAME_MAGNET: u64 = 0x0048_e918;
const ALLOC_NAME_AVA_SPLINE: u64 = 0x0048_e928;
const ALLOC_NAME_TEX_FLIP: u64 = 0x0048_e958;
const ALLOC_NAME_BOOST: u64 = 0x0048_e968;
const ALLOC_NAME_ROLLER: u64 = 0x0048_e908;
const ALLOC_FLAGS: u64 = 0x2000_0000;

const BOX_SCRATCH_BYTES: u32 = 0x40;
const BOX_OLD_OFF: u32 = 0x20;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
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

/// A virtual slot `{ i16 delta; i16; u32 fn }` at `vt + off` as `(delta_low32, fn_low32)`.
#[inline]
fn slot(c: &mut Cpu, vt: u32, off: u32) -> (u32, u32) {
    let delta = c.lh(vt.wrapping_add(off)) as u32;
    let func = c.lw(vt.wrapping_add(off + 4)) as u32;
    (delta, func)
}

fn install_modifier_slot(
    c: &mut Cpu,
    this_full: u64,
    modifier_full: u64,
    free_addr: u32,
    set: fn(&mut ModifierBlock, u32),
) -> R<u64> {
    let self_lo = this_full as u32;
    let block = block_of(c, self_lo);
    if block != 0 {
        call_full(c, free_addr, [block, 0, 0, 0, 0, 0, 0, 0])?;
    } else {
        call_full(
            c,
            MOD_OBJ_CREATE_MODIFIER_BLOCK,
            [this_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
    }
    let block = block_of(c, self_lo);
    c.with_view(block as u32, |b| set(b, modifier_full as u32));
    Ok(block)
}

// --- Move-node queries / setters. --------------------------------------------------------------

/// `bool cMoveNode::shouldRebound()` (0x0035_5420): true without a block or node, else the
/// node's v-table slot 8 answer returned whole.
pub fn mod_obj_v14(c: &mut Cpu, this_full: u64) -> R<u64> {
    let self_lo = this_full as u32;
    let block = block_of(c, self_lo);
    if block == 0 {
        return Ok(1);
    }
    let node = transform_of(c, block as u32);
    if node == 0 {
        return Ok(1);
    }
    let vt = c.lw(node as u32) as u32;
    let (delta, func) = slot(c, vt, SLOT_V14_DELTA);
    call_full(
        c,
        func,
        [
            sx((node as u32).wrapping_add(delta)),
            node,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )
}

/// `void cMoveNode_addTexFlipModifier(cMoveNode*, void*)` (0x0035_55a8): create the block if
/// absent (or free its old tex-flip modifier) and store `v` at `block+8`; leaves the block in v0.
pub fn mod_obj_set_tex_flip_modifier(c: &mut Cpu, this_full: u64, modifier_full: u64) -> R<u64> {
    install_modifier_slot(
        c,
        this_full,
        modifier_full,
        MODIFIER_BLOCK_FREE_TEX_FLIP,
        |b, v| b.tex_flip = v,
    )
}

/// `void cMoveNode_addPhysicsModifier(cMoveNode*, void*)` (0x0035_5600): same shape, boost slot
/// `block+0xc`.
pub fn mod_obj_set_boost_modifier(c: &mut Cpu, this_full: u64, modifier_full: u64) -> R<u64> {
    install_modifier_slot(
        c,
        this_full,
        modifier_full,
        MODIFIER_BLOCK_FREE_BOOST,
        |b, v| b.boost = v,
    )
}

/// `void cMoveNode::addRailModifier(cMoveNode*, cRailModifier*)` (0x0035_56a8): create the
/// modifier block when absent, then push `item` onto its rail list at `block+0x1c`.
pub fn mod_obj_set_rail_modifier(c: &mut Cpu, this_full: u64, item_full: u64) -> R<()> {
    let self_lo = this_full as u32;
    if block_of(c, self_lo) == 0 {
        call_full(
            c,
            MOD_OBJ_CREATE_MODIFIER_BLOCK,
            [this_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
    }
    let block = block_of(c, self_lo);
    let list = sx((block as u32).wrapping_add(BLOCK_RAILS));
    call_full(
        c,
        RAIL_MODIFIER_LIST_PUSH_FRONT,
        [list, item_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void cMoveNode::onCollide(cMoveNode*, tc, ti, pBeing)` (0x0035_5770) / `ModObj_v40`: forward
/// the virtual collision calls to the block's object, run the script event while the timer at
/// `self+0x20` has expired, and restart it at half the global frame delta. Returns the final v0.
pub fn mod_obj_v40(c: &mut Cpu, this_full: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let self_lo = this_full as u32;
    let block = block_of(c, self_lo);
    if block != 0 {
        let obj = transform_of(c, block as u32);
        if obj != 0 {
            let vt = c.lw(obj as u32) as u32;
            let (delta, func) = slot(c, vt, SLOT_V40_FIRST_DELTA);
            call_full(
                c,
                func,
                [
                    sx((obj as u32).wrapping_add(delta)),
                    a1,
                    a2,
                    obj,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
            let block2 = block_of(c, self_lo);
            let obj2 = transform_of(c, block2 as u32);
            let vt2 = c.lw(obj2 as u32);
            let delta2 = c.lh((vt2 as u32).wrapping_add(SLOT_V40_SECOND_DELTA)) as u32;
            let a0_3 = sx((obj2 as u32).wrapping_add(delta2));
            let ret2 = call_full(c, MOD_OBJ_CALL_SLOT7, [a3, 0, 0, 0, 0, 0, 0, 0])?;
            let func3 = c.lw((vt2 as u32).wrapping_add(SLOT_V40_SECOND_FN)) as u32;
            let ret3 = call_full(c, func3, [a0_3, ret2, 0, 0, 0, 0, 0, 0])?;
            if ret3 == 0 {
                return Ok(0);
            }
        }
    }
    let timer = sx(c.read_object(self_lo, |o: &ModPart| o.countdown));
    if (timer as i64) > 0 {
        return Ok(timer);
    }
    let gp = c.g[GP][0] as u32;
    let cfg = c.lw(gp.wrapping_add(GP_FRAME_DELTA_PTR));
    let word = c.lw((cfg as u32).wrapping_add(FRAME_DELTA)) as u32;
    let bias = word >> 31;
    let half = ((word.wrapping_add(bias)) as i32 >> 1) as u32;
    c.with_view(self_lo, |o: &mut ModPart| o.countdown = half);
    call_full(
        c,
        MOD_OBJ_RUN_SCRIPT_EVENT,
        [this_full, a1, a2, a3, 0, 0, 0, 0],
    )
}

/// `void cMoveNode::setDebounce(cMoveNode*, float seconds)` (0x0035_5858): store
/// `(int)((float)*(int*)(gp->0x2a74->0x10) * seconds)` at `self+0x20`.
pub fn mod_obj_v41(c: &mut Cpu, this_full: u64, secs: FpuF32) {
    let gp = c.g[GP][0] as u32;
    let cfg = c.lw(gp.wrapping_add(GP_FRAME_DELTA_PTR)) as u32;
    let raw = c.bus.read32(cfg.wrapping_add(FRAME_DELTA));
    let product = FpuF32::from_i32(raw as i32) * secs;
    let result = product.to_i32() as u32;
    c.f[0] = product.0;
    c.f[1] = result;
    c.with_view(this_full as u32, |o: &mut ModPart| o.countdown = result);
}

// --- Modifier allocation / construction helpers. -----------------------------------------------

/// `void cMoveNode_addPosition(cMoveNode*, sMoveQuad*)` (0x0035_58b8): allocate and install a
/// position modifier built from `pos`.
pub fn mod_obj_add_position_modifier(c: &mut Cpu, this_full: u64, params_full: u64) -> R<()> {
    let alloc = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0x90, ALLOC_NAME_POSITION, ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    let ctor = call_full(
        c,
        POSITION_MODIFIER_CTOR,
        [alloc, params_full, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        MOD_OBJ_SET_TRANSFORM_MODIFIER,
        [this_full, ctor, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void cMoveNode_addParent(cMoveNode*, a1, a2, sMoveQuad*)` (0x0035_5978): allocate and
/// install a parent modifier built from `(a1, a2, pos)`.
pub fn mod_obj_add_parent_modifier(
    c: &mut Cpu,
    this_full: u64,
    a1: u64,
    a2: u64,
    pos_full: u64,
) -> R<()> {
    let alloc = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0xb0, ALLOC_NAME_PARENT, ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    let ctor = call_full(
        c,
        PARENT_MODIFIER_CTOR,
        [alloc, a1, a2, pos_full, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        MOD_OBJ_SET_TRANSFORM_MODIFIER,
        [this_full, ctor, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void cMoveNode_addMagnet(cMoveNode*, a1, float, float)` (0x0035_59f8): allocate and install
/// a magnet modifier with the instance at `self+0x18`, `a1` and the two floats.
pub fn mod_obj_add_magnet_modifier(
    c: &mut Cpu,
    this_full: u64,
    a1_full: u64,
    f12: FpuF32,
    f13: FpuF32,
) -> R<()> {
    let alloc = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0xb0, ALLOC_NAME_MAGNET, ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    let instance = sx(node_instance(c, this_full as u32));
    c.f[12] = f12.0;
    c.f[13] = f13.0;
    let ctor = call_full(
        c,
        MAGNET_MODIFIER_CTOR,
        [alloc, instance, a1_full, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        MOD_OBJ_SET_TRANSFORM_MODIFIER,
        [this_full, ctor, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void cMoveNode_addAvaSpline(cMoveNode*)` (0x0035_5a78): unless the global active flag
/// `gp+0x9d4` is set, allocate and install an Ava spline modifier for `self+0x18`.
pub fn mod_obj_add_ava_spline_modifier(c: &mut Cpu, this_full: u64) -> R<()> {
    let gp = c.g[GP][0] as u32;
    if c.lw(gp.wrapping_add(GP_AVA_SPLINE_ACTIVE)) != 0 {
        return Ok(());
    }
    let alloc = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0x90, ALLOC_NAME_AVA_SPLINE, ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    let instance = sx(node_instance(c, this_full as u32));
    let ctor = call_full(
        c,
        AVA_SPLINE_MODIFIER_CTOR,
        [alloc, instance, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        MOD_OBJ_SET_TRANSFORM_MODIFIER,
        [this_full, ctor, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void cMoveNode_addTexFlip(cMoveNode*, desc)` (0x0035_5bf0): allocate a 0xe8-byte tex-flip
/// modifier, construct it with `(desc, self+0x18)` and install it.
pub fn mod_obj_add_tex_flip_modifier(c: &mut Cpu, this_full: u64, desc_full: u64) -> R<()> {
    let alloc = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0xe8, ALLOC_NAME_TEX_FLIP, ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    let instance = sx(node_instance(c, this_full as u32));
    let ctor = call_full(
        c,
        TEX_FLIP_MODIFIER_CTOR,
        [alloc, desc_full, instance, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        MOD_OBJ_SET_TEX_FLIP_MODIFIER,
        [this_full, ctor, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void cMoveNode_addBoost(cMoveNode*, desc)` (0x0035_5c50): allocate a 0x50-byte boost
/// modifier, construct it with `(desc, self+0x18)` and install it.
pub fn mod_obj_add_boost_modifier(c: &mut Cpu, this_full: u64, desc_full: u64) -> R<()> {
    let alloc = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0x50, ALLOC_NAME_BOOST, ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    let instance = sx(node_instance(c, this_full as u32));
    let ctor = call_full(
        c,
        BOOST_MODIFIER_CTOR,
        [alloc, desc_full, instance, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        MOD_OBJ_SET_BOOST_MODIFIER,
        [this_full, ctor, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void cMoveNode::addRoller(const tAddRollerData&, const tIntersectInfo*, const tCollideInfo*)`
/// (0x0035_5db8): allocate a 0x2d0-byte roller modifier, construct it with the three incoming
/// pointers and install it.
pub fn mod_obj_add_roller_modifier(
    c: &mut Cpu,
    this_full: u64,
    a1: u64,
    a2: u64,
    a3: u64,
) -> R<()> {
    let alloc = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0x2d0, ALLOC_NAME_ROLLER, ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    let ctor = call_full(c, ROLLER_MODIFIER_CTOR, [alloc, a1, a2, a3, 0, 0, 0, 0])?;
    call_full(
        c,
        MOD_OBJ_SET_TRANSFORM_MODIFIER,
        [this_full, ctor, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- Move-node queries / overlap system. -------------------------------------------------------

/// VU0 `vadd`/`vsub` corner of the object position quadword at `pos+0x30` with the radius vector,
/// publishing the final VF3/VF4/VF5 state.
fn corner_by_radius(c: &mut Cpu, pos_lo: u32, radius: Vec4, add: bool) -> Vec4 {
    let p = Vec4::from_bits(c.bus.read128(pos_lo.wrapping_add(POSITION_CORNER)));
    let corner = if add {
        Vec4 {
            x: p.x + radius.x,
            y: p.y + radius.y,
            z: p.z + radius.z,
            w: p.w + radius.w,
        }
    } else {
        Vec4 {
            x: p.x - radius.x,
            y: p.y - radius.y,
            z: p.z - radius.z,
            w: p.w - radius.w,
        }
    };
    vu0_scratch::set_vf(c, 3, 0b1111, p);
    vu0_scratch::set_vf(c, 4, 0b1111, radius);
    vu0_scratch::set_vf(c, 5, 0b1111, corner);
    corner
}

/// `void cMoveNode::updateOverlapSystem()` (0x0035_68b0): keep the modifier block's old bounds
/// (`GetTransformBounds`, read typed through `read_box`), rebuild them around the object's
/// position with the block radius, move the object in the spatial hash from
/// the old bounds to the new ones, then notify the block implementation (slot 0xc0).
pub fn mod_obj_v50(c: &mut Cpu, this_full: u64) -> R<()> {
    let self_lo = this_full as u32;
    let block = block_of(c, self_lo);
    if block == 0 {
        return Ok(());
    }
    let imp = transform_of(c, block as u32);
    if imp == 0 {
        return Ok(());
    }
    with_frame(c, BOX_SCRATCH_BYTES, |c, base| -> R<()> {
        let bounds = call_full(
            c,
            MODIFIER_BLOCK_GET_TRANSFORM_BOUNDS,
            [block, 0, 0, 0, 0, 0, 0, 0],
        )?;
        // The old box: the transform modifier's typed `tBoundBox` (guest bytes when no typed box
        // lives there); `lq` ignores the low four address bits.
        let (old_min, old_max) = read_box(c, bounds as u32 & !0xf, |b| {
            (
                Vec4::from_f32s(b.min).to_bits(),
                Vec4::from_f32s(b.max).to_bits(),
            )
        });
        c.bus.write128(base.wrapping_add(BOX_OLD_OFF), old_min);
        c.bus
            .write128(base.wrapping_add(BOX_OLD_OFF + 0x10), old_max);

        let block_now = block_of(c, self_lo);
        call_full(
            c,
            MODIFIER_BLOCK_GET_TRANSFORM_RADIUS,
            [block_now, 0, 0, 0, 0, 0, 0, 0],
        )?;
        let r = c.f[0];
        let radius = Vec4 {
            x: VuF32(r),
            y: VuF32(r),
            z: VuF32(r),
            w: VuF32(0),
        };

        let vt = c.lw(self_lo.wrapping_add(OBJ_VTABLE)) as u32;
        let (delta1, func1) = slot(c, vt, SLOT_POS_DELTA);
        let pos1 = call_full(
            c,
            func1,
            [sx(self_lo.wrapping_add(delta1)), 0, 0, 0, 0, 0, 0, 0],
        )?;
        let corner_min = corner_by_radius(c, pos1 as u32, radius, false);
        // Old `lq 2` loads both quadword halves into V0's two lanes, and `sq 2` stores them
        // intact even after the `V1 = vtable` reload; the vtable is re-read before the store
        // for the second slot only.
        let vt_after = c.lw(self_lo.wrapping_add(OBJ_VTABLE));
        c.bus.write128(base, corner_min.to_bits());

        let vt_lo = vt_after as u32;
        let (delta2, func2) = slot(c, vt_lo, SLOT_POS_DELTA);
        let pos2 = call_full(
            c,
            func2,
            [sx(self_lo.wrapping_add(delta2)), 0, 0, 0, 0, 0, 0, 0],
        )?;
        let corner_max = corner_by_radius(c, pos2 as u32, radius, true);
        let block_now = block_of(c, self_lo);
        c.bus
            .write128(base.wrapping_add(0x10), corner_max.to_bits());
        call_full(
            c,
            MODIFIER_BLOCK_SET_TRANSFORM_BOUNDS,
            [block_now, sx(base), 0, 0, 0, 0, 0, 0],
        )?;
        let obj = sx(node_instance(c, self_lo));
        let nash = call_full(c, WORLD_GET_NASH, [0; 8])?;
        call_full(
            c,
            SPATIAL_HASH_UPDATE,
            [
                nash,
                0,
                obj,
                sx(base),
                sx(base.wrapping_add(BOX_OLD_OFF)),
                0,
                0,
                0,
            ],
        )?;
        let imp_vt = c.lw(imp as u32) as u32;
        let (delta3, func3) = slot(c, imp_vt, SLOT_POS_DELTA);
        call_full(
            c,
            func3,
            [sx((imp as u32).wrapping_add(delta3)), 0, 0, 0, 0, 0, 0, 0],
        )?;
        Ok(())
    })
}

/// `int cMoveNode::intersect(cWorldIntersectType&, tIntersectInfo*, int, int)` (0x0035_6a70):
/// forward the four incoming arguments (a1..a3, t0) to the node's v-table slot 21, or 0 without
/// a block/node.
pub fn mod_obj_v39(c: &mut Cpu, this_full: u64, a1: u64, a2: u64, a3: u64, flags: u64) -> R<u64> {
    let self_lo = this_full as u32;
    let block = block_of(c, self_lo);
    if block == 0 {
        return Ok(0);
    }
    let node = transform_of(c, block as u32);
    if node == 0 {
        return Ok(0);
    }
    let vt = c.lw(node as u32) as u32;
    let (delta, func) = slot(c, vt, SLOT_V39_DELTA);
    call_full(
        c,
        func,
        [
            sx((node as u32).wrapping_add(delta)),
            a1,
            a2,
            a3,
            flags,
            node,
            0,
            0,
        ],
    )
}

/// `void cMoveNode::applyForce(const tIntersectInfo&, const t4Vector&)` (0x0035_6ab8) /
/// `ModObj_v43`: forward `(a1, a2)` to the modifier block's slot-43 forwarder.
pub fn mod_obj_v43(c: &mut Cpu, this_full: u64, a1: u64, a2: u64) -> R<()> {
    let self_lo = this_full as u32;
    let block = block_of(c, self_lo);
    if block != 0 {
        call_full(
            c,
            MODIFIER_BLOCK_FORWARD_V43,
            [block, a1, a2, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

/// `void cMoveNode::updateIntersectInfo(tIntersectInfo&)` (0x0035_6ae0) / `ModObj_v42`: forward
/// `a1` to the modifier block's slot-22 forwarder.
pub fn mod_obj_v42(c: &mut Cpu, this_full: u64, a1: u64) -> R<()> {
    let self_lo = this_full as u32;
    let block = block_of(c, self_lo);
    if block != 0 {
        call_full(c, MODIFIER_BLOCK_FORWARD_V42, [block, a1, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `bool cMoveNode::hasFocusCount()` (0x0035_6bf0): true when the block node's slot 26 answers
/// exactly 2 (whole 64-bit comparison).
pub fn mod_obj_v20(c: &mut Cpu, this_full: u64) -> R<u64> {
    let self_lo = this_full as u32;
    let block = block_of(c, self_lo);
    if block == 0 {
        return Ok(0);
    }
    let node = transform_of(c, block as u32);
    if node == 0 {
        return Ok(0);
    }
    let vt = c.lw(node as u32) as u32;
    let (delta, func) = slot(c, vt, SLOT_NODE_DELTA);
    let answer = call_full(
        c,
        func,
        [
            sx((node as u32).wrapping_add(delta)),
            node,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(if answer == 2 { 1 } else { 0 })
}

/// `int cMoveNode::incFocusCount(tInstanceRecord*)` (0x0035_6c48): when the block node's slot
/// 26 answers 2, add a reference through `MultiSplineModifier_AddRef(node, a1)`, else 0.
pub fn mod_obj_v21(c: &mut Cpu, this_full: u64, a1_full: u64) -> R<u64> {
    let self_lo = this_full as u32;
    let block = block_of(c, self_lo);
    if block == 0 {
        return Ok(0);
    }
    let node = transform_of(c, block as u32);
    if node == 0 {
        return Ok(0);
    }
    let vt = c.lw(node as u32) as u32;
    let (delta, func) = slot(c, vt, SLOT_NODE_DELTA);
    let answer = call_full(
        c,
        func,
        [
            sx((node as u32).wrapping_add(delta)),
            node,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    if answer != 2 {
        return Ok(0);
    }
    let block2 = block_of(c, self_lo);
    let node2 = transform_of(c, block2 as u32);
    call_full(
        c,
        MULTI_SPLINE_MODIFIER_ADD_REF,
        [node2, a1_full, 0, 0, 0, 0, 0, 0],
    )
}

/// `int cMoveNode::getFocusCount()` (0x0035_6d48): when the block node's slot 26 answers 2,
/// return its state word at `node+0x34`, else 0.
pub fn mod_obj_v23(c: &mut Cpu, this_full: u64) -> R<u64> {
    let self_lo = this_full as u32;
    let block = block_of(c, self_lo);
    if block == 0 {
        return Ok(0);
    }
    let node = transform_of(c, block as u32);
    if node == 0 {
        return Ok(0);
    }
    let vt = c.lw(node as u32) as u32;
    let (delta, func) = slot(c, vt, SLOT_NODE_DELTA);
    let answer = call_full(
        c,
        func,
        [
            sx((node as u32).wrapping_add(delta)),
            node,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    if answer != 2 {
        return Ok(0);
    }
    let block2 = block_of(c, self_lo);
    let node2 = transform_of(c, block2 as u32);
    let count = c.read_object(node2 as u32, |m: &MultiSplineModifier| m.focus_count);
    Ok(sx(count))
}

// --- ModObj_Render (0x00356298). ---------------------------------------------------------------

/// `void ModObj_Render(ModObj* self)` (0x356298). Draws the object unless its model's layer
/// (`+0x7d`) or pass (`+0x7e`) is switched off, the model's flags (`+8`) lack bit 2, the object is
/// hidden (`+0x28`), the camera test (the graphics manager's slot 93 over the object's own bounds
/// or the model's box) answers 1, or (model box only) the world occludes it. First it renders the
/// modifier block. Draw flags: 0x2000 (the block implementation's kind slot answered 7), 0x400
/// (camera-tested), 0x20 (the test answered neither 0 nor 1), 2 (UV scroll). The draw is the
/// graphics manager's slot 0x2f8 with the model, the extra part, the object's matrix (its own
/// matrix slot, or the identity with the own-matrix pointer), the UV-scroll matrix and `self+0x24`
/// in `f12`.
pub fn mod_obj_render(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let cache = current_cache(c);
    let model = sx(node_instance(c, this)) as u32;
    let visible = instance_loaded(c, cache, model);
    if !visible {
        return Ok(());
    }

    let mut flags: u32 = 0;
    let gfx = c.lw(gp.wrapping_add(GP_GFX_MAN)) as u32;
    let block = block_of(c, this);
    if block != 0 {
        call_full(c, MODIFIER_BLOCK_RENDER, [block, 0, 0, 0, 0, 0, 0, 0])?;
        let block = block_of(c, this);
        let imp = transform_of(c, block as u32);
        if imp != 0 {
            let vt = c.lw(imp as u32) as u32;
            let (delta, func) = slot(c, vt, SLOT_IMPL_KIND);
            let kind = call_full(
                c,
                func,
                [sx((imp as u32).wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
            )?;
            if kind == 7 {
                flags |= 0x2000;
            }
        }
    }
    let model = sx(node_instance(c, this)) as u32;
    if c.lw(model.wrapping_add(MODEL_FLAGS)) & 4 == 0 {
        return Ok(());
    }
    if c.read_object(this, |o: &ModPart| o.hidden) != 0 {
        return Ok(());
    }

    // Scratch: box min/max quads (+0/+0x10) and UV matrix (+0..0x40), view matrix (+0x40..0x80).
    with_frame(c, 0x80, |c, base| -> R<()> {
        let (min, max, view) = (base, base.wrapping_add(0x10), base.wrapping_add(0x40));
        let vt = c.lw(this.wrapping_add(OBJ_VTABLE)) as u32;
        let (delta, func) = slot(c, vt, SLOT_OWN_BOUNDS);
        let own_bounds = call_full(c, func, [sx(this.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0])?;
        let (test_fn, test_args) = if own_bounds == 0 {
            let model = sx(node_instance(c, this)) as u32;
            let cam_vt = c.lw(gfx.wrapping_add(GFX_CAMERA_VTABLE)) as u32;
            let corner: [u32; 6] =
                std::array::from_fn(|i| rd32(c, model.wrapping_add(MODEL_BOX + 4 * i as u32)));
            let test_delta = c.lh(cam_vt.wrapping_add(CAM_TEST_DELTA)) as u32;
            for i in 0..3u32 {
                wr32(c, min.wrapping_add(4 * i), corner[i as usize]);
                wr32(c, max.wrapping_add(4 * i), corner[3 + i as usize]);
            }
            wr32(c, min.wrapping_add(0xc), FLOAT_ONE);
            wr32(c, max.wrapping_add(0xc), FLOAT_ONE);
            let vt = c.lw(gfx.wrapping_add(GFX_CAMERA_VTABLE)) as u32;
            let (qd, qf) = slot(c, vt, CAM_VIEW_SLOT);
            call_full(
                c,
                qf,
                [sx(view), sx(gfx.wrapping_add(qd)), 0, 0, 0, 0, 0, 0],
            )?;
            let test_fn = c.lw(cam_vt.wrapping_add(CAM_TEST_FN)) as u32;
            (
                test_fn,
                [sx(gfx.wrapping_add(test_delta)), sx(min), sx(max), sx(view)],
            )
        } else {
            let vt = c.lw(this.wrapping_add(OBJ_VTABLE)) as u32;
            let (delta, func) = slot(c, vt, SLOT_GET_BOUNDS);
            let bounds = call_full(c, func, [sx(this.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0])?;
            let cam_vt = c.lw(gfx.wrapping_add(GFX_CAMERA_VTABLE)) as u32;
            let test_delta = c.lh(cam_vt.wrapping_add(CAM_TEST_DELTA)) as u32;
            let (qd, qf) = slot(c, cam_vt, CAM_VIEW_SLOT);
            call_full(
                c,
                qf,
                [sx(view), sx(gfx.wrapping_add(qd)), 0, 0, 0, 0, 0, 0],
            )?;
            let test_fn = c.lw(cam_vt.wrapping_add(CAM_TEST_FN)) as u32;
            (
                test_fn,
                [
                    sx(gfx.wrapping_add(test_delta)),
                    bounds,
                    sx((bounds as u32).wrapping_add(0x10)),
                    sx(view),
                ],
            )
        };
        let [a0, a1, a2, a3] = test_args;
        let answer = call_full(c, test_fn, [a0, a1, a2, a3, 0, 0, 0, 0])?;
        if answer == 1 {
            return Ok(());
        }
        flags |= 0x400;
        if answer != 0 {
            flags |= 0x20;
        }
        if own_bounds == 0 {
            let model = sx(node_instance(c, this)) as u32;
            let occluded = call_full(
                c,
                WORLD_IS_OCCLUDED,
                [sx(model.wrapping_add(MODEL_OCCLUDER)), 0, 0, 0, 0, 0, 0, 0],
            )?;
            if occluded != 0 {
                return Ok(());
            }
        }

        // The object's matrix (and its own extra matrix when the slot says it has one).
        let vt = c.lw(this.wrapping_add(OBJ_VTABLE)) as u32;
        let (delta, func) = slot(c, vt, SLOT_HAS_OWN_MATRIX);
        let has_own = call_full(c, func, [sx(this.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0])? != 0;
        let vt = c.lw(this.wrapping_add(OBJ_VTABLE)) as u32;
        let (own_matrix, matrix) = if has_own {
            let (delta, func) = slot(c, vt, SLOT_GET_OWN_MATRIX);
            let own = call_full(c, func, [sx(this.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0])?;
            (own, IDENTITY_MATRIX)
        } else {
            let (delta, func) = slot(c, vt, SLOT_GET_MATRIX);
            let m = call_full(c, func, [sx(this.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0])?;
            (0, m)
        };

        // The UV-scroll matrix of the modifier block (the lent buffer receives it). That call can
        // change what was read before it.
        let part = |o: &ModPart| (o.block, o.alpha.to_bits());
        let (block, mut alpha) = c.read_object(this, part);
        let (uv, mut flip) = match block {
            0 => (0, 0),
            block => c.read_object(block, |b: &ModifierBlock| (sx(b.uv_scroll), sx(b.tex_flip))),
        };
        let mut uv_matrix = 0u64;
        if uv != 0 {
            uv_matrix = call_full(c, UV_SCROLL_GET_MATRIX, [uv, sx(base), 0, 0, 0, 0, 0, 0])?;
            flags |= 2;
            let block;
            (block, alpha) = c.read_object(this, part);
            flip = match block {
                0 => 0,
                block => tex_flip_of(c, block),
            };
        }
        // The texture flipper's material (+0x24 into it), else the model's `+0x94`.
        let extra = if flip != 0 {
            sx((flip as u32).wrapping_add(0x24))
        } else {
            let model = sx(node_instance(c, this)) as u32;
            c.lw(model.wrapping_add(MODEL_EXTRA))
        };

        // draw(gfx, model, extra, matrix, own matrix, uv matrix, flags; alpha in f12).
        let cam_vt = c.lw(gfx.wrapping_add(GFX_CAMERA_VTABLE)) as u32;
        c.f[12] = alpha;
        let (dd, df) = slot(c, cam_vt, CAM_DRAW_SLOT);
        let model = sx(node_instance(c, this));
        call_full(
            c,
            df,
            [
                sx(gfx.wrapping_add(dd)),
                model,
                extra,
                matrix,
                own_matrix,
                uv_matrix,
                flags as u64,
                0,
            ],
        )?;
        Ok(())
    })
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

fn a_mod_obj_v14(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_v14(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_mod_obj_set_tex_flip_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_set_tex_flip_modifier(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_mod_obj_set_boost_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_set_boost_modifier(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_mod_obj_set_rail_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_set_rail_modifier(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_mod_obj_v40(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_v40(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_mod_obj_v41(c: &mut Cpu) {
    mod_obj_v41(c, arg64(c, 0), farg(c, 0));
    ret(c);
}

fn a_mod_obj_add_position_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_add_position_modifier(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_mod_obj_add_parent_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_add_parent_modifier(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_mod_obj_add_magnet_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_add_magnet_modifier(c, arg64(c, 0), arg64(c, 1), farg(c, 0), farg(c, 1));
    done_void(c, ra, r);
}

fn a_mod_obj_add_ava_spline_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_add_ava_spline_modifier(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_mod_obj_add_tex_flip_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_add_tex_flip_modifier(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_mod_obj_add_boost_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_add_boost_modifier(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_mod_obj_add_roller_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_add_roller_modifier(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_mod_obj_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_render(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_mod_obj_v50(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_v50(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_mod_obj_v39(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_v39(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_mod_obj_v43(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_v43(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_mod_obj_v42(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_v42(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_mod_obj_v20(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_v20(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_mod_obj_v21(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_v21(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_mod_obj_v23(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_v23(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0035_5420, a_mod_obj_v14, "ModObj_v14"),
    (
        0x0035_55a8,
        a_mod_obj_set_tex_flip_modifier,
        "ModObj_SetTexFlipModifier",
    ),
    (
        0x0035_5600,
        a_mod_obj_set_boost_modifier,
        "ModObj_SetBoostModifier",
    ),
    (
        0x0035_56a8,
        a_mod_obj_set_rail_modifier,
        "ModObj_SetRailModifier",
    ),
    (0x0035_5770, a_mod_obj_v40, "ModObj_v40"),
    (0x0035_5858, a_mod_obj_v41, "ModObj_v41"),
    (
        0x0035_58b8,
        a_mod_obj_add_position_modifier,
        "ModObj_AddPositionModifier",
    ),
    (
        0x0035_5978,
        a_mod_obj_add_parent_modifier,
        "ModObj_AddParentModifier",
    ),
    (
        0x0035_59f8,
        a_mod_obj_add_magnet_modifier,
        "ModObj_AddMagnetModifier",
    ),
    (
        0x0035_5a78,
        a_mod_obj_add_ava_spline_modifier,
        "ModObj_AddAvaSplineModifier",
    ),
    (
        0x0035_5bf0,
        a_mod_obj_add_tex_flip_modifier,
        "ModObj_AddTexFlipModifier",
    ),
    (
        0x0035_5c50,
        a_mod_obj_add_boost_modifier,
        "ModObj_AddBoostModifier",
    ),
    (
        0x0035_5db8,
        a_mod_obj_add_roller_modifier,
        "ModObj_AddRollerModifier",
    ),
    (0x0035_6298, a_mod_obj_render, "ModObj_Render"),
    (0x0035_68b0, a_mod_obj_v50, "ModObj_v50"),
    (0x0035_6a70, a_mod_obj_v39, "ModObj_v39"),
    (0x0035_6ab8, a_mod_obj_v43, "ModObj_v43"),
    (0x0035_6ae0, a_mod_obj_v42, "ModObj_v42"),
    (0x0035_6bf0, a_mod_obj_v20, "ModObj_v20"),
    (0x0035_6c48, a_mod_obj_v21, "ModObj_v21"),
    (0x0035_6d48, a_mod_obj_v23, "ModObj_v23"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::difftest::{maybe_stale, store32};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, T2, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::world::World;

    const MODEL_LAYER: u32 = 0x7d;
    const MODEL_PASS: u32 = 0x7e;

    /// The typed words as the guest lays them out.
    const NODE_STATE: u32 = 0x34;
    const OBJ_ALPHA: u32 = 0x24;
    const OBJ_HIDDEN: u32 = 0x28;
    const BLOCK_UV_SCROLL: u32 = 0x04;
    const BLOCK_EXTRA: u32 = 0x08;
    const OBJ_BLOCK: u32 = 0x1c;
    const OBJ_TIMER: u32 = 0x20;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `movenode`).
    const GATE: u32 = DATA + 0x2cc0;
    const MAGIC: u32 = 0x5e22_001d;

    // This module's fixture range: DATA + 0x1c_0000 ..
    const F: u32 = DATA + 0x1c_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const JOURNAL: u32 = F + 0x1000;

    // Config words at CFG (all zeroed by prepare; fixtures write what they need).
    const CFG_UNWIND: u32 = 0x00;
    const CFG_ALLOC_RET: u32 = 0x08;
    const CFG_CTOR_RET: u32 = 0x10;
    const CFG_SMALL_RET: u32 = 0x18;
    const CFG_ADDREF_RET: u32 = 0x20;
    const CFG_CALLSLOT_RET: u32 = 0x28;
    const CFG_RUNSCRIPT_RET: u32 = 0x30;
    const CFG_BOUNDS_RET: u32 = 0x38;
    const CFG_NASH_RET: u32 = 0x40;
    const CFG_RADIUS_BITS: u32 = 0x48;
    const CFG_RET: u32 = 0x50;
    const CFG_MUT_ADDR: u32 = 0x58;
    const CFG_MUT_VAL: u32 = 0x5c;
    const CFG_BLOCK: u32 = 0x60;
    const CFG_SELF_ADDR: u32 = 0x64;
    const CFG_NEW_VT: u32 = 0x68;
    const CFG_POS1: u32 = 0x70;
    const CFG_POS2: u32 = 0x78;
    const CFG_POS_COUNT: u32 = 0x80;
    const CFG_MUT_ADDR2: u32 = 0x84;
    const CFG_MUT_VAL2: u32 = 0x88;
    // `ModObj_Render` scripted answers (64-bit lanes).
    const CFG_R_KIND: u32 = 0x100;
    const CFG_R_OWN: u32 = 0x108;
    const CFG_R_BOUNDS: u32 = 0x110;
    const CFG_R_TEST: u32 = 0x118;
    const CFG_R_HAS: u32 = 0x120;
    const CFG_R_OWNM: u32 = 0x128;
    const CFG_R_MATRIX: u32 = 0x130;
    const CFG_R_OCC: u32 = 0x138;
    const CFG_R_UV: u32 = 0x140;
    /// The block that the block's render, and the UV matrix call, leave in the object (0: its own).
    const CFG_R_BLOCK_RENDER: u32 = 0x148;
    const CFG_R_BLOCK_UV: u32 = 0x14c;
    /// The alpha that the UV matrix call leaves in the object (0: its own).
    const CFG_R_ALPHA_UV: u32 = 0x150;

    // Fixture objects (all 16-byte aligned).
    const SELF: u32 = F + 0x2000;
    const BLOCK: u32 = F + 0x2100;
    const NODE: u32 = F + 0x2200;
    const VT: u32 = F + 0x2300;
    const VT2: u32 = F + 0x2400;
    const BLOCK2: u32 = F + 0x2500;
    const NODE2: u32 = F + 0x2600;
    const BLOCK3: u32 = F + 0x2700;
    const NODE3: u32 = F + 0x2800;
    const POS: u32 = F + 0x2900;
    const OLD_BOX: u32 = F + 0x2a00;
    const POS2: u32 = F + 0x2b00;
    const INSTANCE: u32 = F + 0x2c00;
    const CONFIG: u32 = F + 0x2d00;

    // Journal slots (0x40 bytes each).
    const J_ALLOC: u32 = 0;
    const J_CTOR_POS: u32 = 1;
    const J_CTOR_PARENT: u32 = 2;
    const J_CTOR_MAGNET: u32 = 3;
    const J_CTOR_AVA: u32 = 4;
    const J_CTOR_TEX: u32 = 5;
    const J_CTOR_BOOST: u32 = 6;
    const J_CTOR_ROLLER: u32 = 7;
    const J_SET_TRANSFORM: u32 = 8;
    const J_CREATE_BLOCK: u32 = 9;
    const J_FREE_TEX: u32 = 10;
    const J_FREE_BOOST: u32 = 11;
    const J_RAIL_PUSH: u32 = 12;
    const J_SET_TEX: u32 = 13;
    const J_SET_BOOST: u32 = 14;
    const J_FWD_V43: u32 = 15;
    const J_FWD_V42: u32 = 16;
    const J_ADDREF: u32 = 17;
    const J_CALLSLOT7: u32 = 18;
    const J_RUNSCRIPT: u32 = 19;
    const J_MISS_V40_FIRST: u32 = 20;
    const J_MISS_V39: u32 = 21;
    const J_MISS_V40_THIRD: u32 = 22;
    const J_BOX_SET: u32 = 23;
    const J_BOX_NEW: u32 = 24;
    const J_BOX_OLD: u32 = 25;
    const J_SPATIAL_ARGS: u32 = 26;
    const J_NASH_ARGS: u32 = 27;
    const J_MISS_NOTIFY: u32 = 28;
    const J_GET_BOUNDS: u32 = 29;
    const J_GET_RADIUS: u32 = 30;
    const J_DRAW: u32 = 31;

    // Synthetic miss targets (not game functions; all in the fixture data range).
    const T_RET_VALUE: u32 = F + 0x7000;
    const T_MUTATE_RET: u32 = F + 0x7010;
    const T_UNWIND: u32 = F + 0x7020;
    const T_ARGJ: u32 = F + 0x7030;
    const T_V40_FIRST: u32 = F + 0x7040;
    const T_V40_THIRD: u32 = F + 0x7050;
    const T_V40_THIRD2: u32 = F + 0x7060;
    const T_POS1: u32 = F + 0x7070;
    const T_POS2: u32 = F + 0x7080;
    const T_POS_TOGGLE: u32 = F + 0x7090;
    const T_NOTIFY_A: u32 = F + 0x70a0;
    const T_NOTIFY_B: u32 = F + 0x70b0;
    const T_R_KIND: u32 = F + 0x70c0;
    const T_R_OWN: u32 = F + 0x70d0;
    const T_R_BOUNDS: u32 = F + 0x70e0;
    const T_R_VIEW: u32 = F + 0x70f0;
    const T_R_TEST: u32 = F + 0x7100;
    const T_R_HAS: u32 = F + 0x7110;
    const T_R_OWNM: u32 = F + 0x7120;
    const T_R_MATRIX: u32 = F + 0x7130;
    const T_R_DRAW: u32 = F + 0x7140;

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

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put_slot(c: &mut Cpu, vt: u32, off: u32, delta: u16, target: u32) {
        put16(c, vt + off, delta);
        put32(c, vt + off + 4, target);
    }

    fn journal(c: &mut Cpu, slot: u32, idx: u32, v: u64) {
        c.bus.write64(JOURNAL + slot * 0x40 + idx * 8, v);
    }

    fn journal_bytes(c: &mut Cpu, slot: u32, src: u32, len: u32) {
        for i in 0..len {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(JOURNAL + slot * 0x40 + i, b);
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
                    { $body }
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
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            let a3 = c.g[A3][0];
            j_all(c, J_ALLOC, [a0, a1, a2, a3]);
            c.f[12] = 0xdead_beef;
            c.f[13] = 0x1234_5678;
            c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC_RET);
        };
        fake_ctor_position s11 OVERRIDE_00356EB8 f_00356eb8__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            journal(c, J_CTOR_POS, 0, a0);
            journal(c, J_CTOR_POS, 1, a1);
            c.g[V0][0] = c.bus.read64(CFG + CFG_CTOR_RET);
        };
        fake_ctor_parent s11 OVERRIDE_00357038 f_00357038__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            let a3 = c.g[A3][0];
            j_all(c, J_CTOR_PARENT, [a0, a1, a2, a3]);
            c.g[V0][0] = c.bus.read64(CFG + CFG_CTOR_RET);
        };
        fake_ctor_magnet s11 OVERRIDE_003572E0 f_003572e0__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            let f12 = c.f[12] as u64;
            let f13 = c.f[13] as u64;
            journal(c, J_CTOR_MAGNET, 0, a0);
            journal(c, J_CTOR_MAGNET, 1, a1);
            journal(c, J_CTOR_MAGNET, 2, a2);
            journal(c, J_CTOR_MAGNET, 3, f12);
            journal(c, J_CTOR_MAGNET, 4, f13);
            c.g[V0][0] = c.bus.read64(CFG + CFG_CTOR_RET);
        };
        fake_ctor_ava s11 OVERRIDE_00357750 f_00357750__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            journal(c, J_CTOR_AVA, 0, a0);
            journal(c, J_CTOR_AVA, 1, a1);
            c.g[V0][0] = c.bus.read64(CFG + CFG_CTOR_RET);
        };
        fake_ctor_texflip s12 OVERRIDE_0035F0B8 f_0035f0b8__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            journal(c, J_CTOR_TEX, 0, a0);
            journal(c, J_CTOR_TEX, 1, a1);
            journal(c, J_CTOR_TEX, 2, a2);
            c.g[V0][0] = c.bus.read64(CFG + CFG_CTOR_RET);
        };
        fake_ctor_boost s11 OVERRIDE_00342768 f_00342768__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            journal(c, J_CTOR_BOOST, 0, a0);
            journal(c, J_CTOR_BOOST, 1, a1);
            journal(c, J_CTOR_BOOST, 2, a2);
            c.g[V0][0] = c.bus.read64(CFG + CFG_CTOR_RET);
        };
        fake_ctor_roller s11 OVERRIDE_0035DA70 f_0035da70__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            let a3 = c.g[A3][0];
            j_all(c, J_CTOR_ROLLER, [a0, a1, a2, a3]);
            c.g[V0][0] = c.bus.read64(CFG + CFG_CTOR_RET);
        };
        fake_set_transform s11 OVERRIDE_003554B0 f_003554b0__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            journal(c, J_SET_TRANSFORM, 0, a0);
            journal(c, J_SET_TRANSFORM, 1, a1);
            c.g[V0][0] = 0;
        };
        fake_create_block s11 OVERRIDE_00355468 f_00355468__generated |c| {
            let a0 = c.g[A0][0];
            journal(c, J_CREATE_BLOCK, 0, a0);
            let block = c.bus.read32(CFG + CFG_BLOCK);
            store32(c, (a0 as u32).wrapping_add(OBJ_BLOCK), block);
            c.g[V0][0] = 0;
        };
        fake_free_tex s11 OVERRIDE_00353150 f_00353150__generated |c| {
            let a0 = c.g[A0][0];
            journal(c, J_FREE_TEX, 0, a0);
            c.g[V0][0] = 0;
        };
        fake_free_boost s11 OVERRIDE_00353188 f_00353188__generated |c| {
            let a0 = c.g[A0][0];
            journal(c, J_FREE_BOOST, 0, a0);
            c.g[V0][0] = 0;
        };
        fake_rail_push s11 OVERRIDE_0035B670 f_0035b670__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            journal(c, J_RAIL_PUSH, 0, a0);
            journal(c, J_RAIL_PUSH, 1, a1);
            c.g[V0][0] = 0;
        };
        fake_set_tex s11 OVERRIDE_003555A8 f_003555a8__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            journal(c, J_SET_TEX, 0, a0);
            journal(c, J_SET_TEX, 1, a1);
            c.g[V0][0] = c.bus.read64(CFG + CFG_SMALL_RET);
        };
        fake_set_boost s11 OVERRIDE_00355600 f_00355600__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            journal(c, J_SET_BOOST, 0, a0);
            journal(c, J_SET_BOOST, 1, a1);
            c.g[V0][0] = c.bus.read64(CFG + CFG_SMALL_RET);
        };
        fake_fwd_v43 s11 OVERRIDE_00353020 f_00353020__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            journal(c, J_FWD_V43, 0, a0);
            journal(c, J_FWD_V43, 1, a1);
            journal(c, J_FWD_V43, 2, a2);
            c.g[V0][0] = 0;
        };
        fake_fwd_v42 s11 OVERRIDE_00353098 f_00353098__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            journal(c, J_FWD_V42, 0, a0);
            journal(c, J_FWD_V42, 1, a1);
            c.g[V0][0] = 0;
        };
        fake_addref s11 OVERRIDE_0035AAD0 f_0035aad0__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            journal(c, J_ADDREF, 0, a0);
            journal(c, J_ADDREF, 1, a1);
            c.g[V0][0] = c.bus.read64(CFG + CFG_ADDREF_RET);
        };
        fake_callslot7 s09 OVERRIDE_002D1B30 f_002d1b30__generated |c| {
            let a0 = c.g[A0][0];
            journal(c, J_CALLSLOT7, 0, a0);
            let addr = c.bus.read32(CFG + CFG_MUT_ADDR2);
            if addr != 0 {
                let val = c.bus.read32(CFG + CFG_MUT_VAL2);
                store32(c, addr, val);
            }
            c.g[V0][0] = c.bus.read64(CFG + CFG_CALLSLOT_RET);
        };
        fake_runscript s11 OVERRIDE_0034FE00 f_0034fe00__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            let a3 = c.g[A3][0];
            j_all(c, J_RUNSCRIPT, [a0, a1, a2, a3]);
            c.g[V0][0] = c.bus.read64(CFG + CFG_RUNSCRIPT_RET);
        };
        fake_get_bounds s11 OVERRIDE_00352B88 f_00352b88__generated |c| {
            let a0 = c.g[A0][0];
            journal(c, J_GET_BOUNDS, 0, a0);
            c.g[V0][0] = c.bus.read64(CFG + CFG_BOUNDS_RET);
        };
        fake_get_radius s11 OVERRIDE_00352BF8 f_00352bf8__generated |c| {
            let a0 = c.g[A0][0];
            journal(c, J_GET_RADIUS, 0, a0);
            c.f[0] = c.bus.read32(CFG + CFG_RADIUS_BITS);
            c.g[V0][0] = 0;
        };
        fake_set_bounds s11 OVERRIDE_00352BC0 f_00352bc0__generated |c| {
            let p = c.g[A1][0] as u32;
            journal_bytes(c, J_BOX_SET, p, 0x20);
            c.g[V0][0] = 0;
        };
        fake_spatial s10 OVERRIDE_003291E0 f_003291e0__generated |c| {
            let new_box = c.g[A3][0] as u32;
            let old_box = c.g[T0][0] as u32;
            journal_bytes(c, J_BOX_NEW, new_box, 0x20);
            journal_bytes(c, J_BOX_OLD, old_box, 0x20);
            let a0 = c.g[A0][0];
            let a2 = c.g[A2][0];
            journal(c, J_SPATIAL_ARGS, 0, a0);
            journal(c, J_SPATIAL_ARGS, 1, a2);
            let addr = c.bus.read32(CFG + CFG_MUT_ADDR);
            if addr != 0 {
                let val = c.bus.read32(CFG + CFG_MUT_VAL);
                store32(c, addr, val);
            }
            c.g[V0][0] = 0;
        };
        fake_block_render s11 OVERRIDE_00352DD0 f_00352dd0__generated |c| {
            swap_block(c, CFG_R_BLOCK_RENDER);
            c.g[V0][0] = 0;
        };
        fake_is_occluded s09 OVERRIDE_002D2058 f_002d2058__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_R_OCC);
        };
        fake_uv_matrix s12 OVERRIDE_0035FC20 f_0035fc20__generated |c| {
            // The matrix goes to the caller's frame, which has room for all of it.
            let (out, sp) = (c.g[A1][0] as u32, c.g[SP][0] as u32);
            assert!(out >= sp && out + 0x40 <= crate::difftest::SP, "matrix buffer {out:#x}");
            for i in 0..0x10u32 {
                c.bus.write32(out + 4 * i, 0x5e2e_0000 + i);
            }
            swap_block(c, CFG_R_BLOCK_UV);
            let alpha = c.bus.read32(CFG + CFG_R_ALPHA_UV);
            if alpha != 0 {
                store32(c, SELF + OBJ_ALPHA, alpha);
            }
            c.g[V0][0] = c.bus.read64(CFG + CFG_R_UV);
        };
        fake_world_nash s09 OVERRIDE_002D1BE0 f_002d1be0__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            let a3 = c.g[A3][0];
            j_all(c, J_NASH_ARGS, [a0, a1, a2, a3]);
            c.g[V0][0] = c.bus.read64(CFG + CFG_NASH_RET);
        };
    }

    /// The object gets the block that the config word holds, if any.
    fn swap_block(c: &mut Cpu, cfg: u32) {
        let block = c.bus.read32(CFG + cfg);
        if block != 0 {
            store32(c, SELF + OBJ_BLOCK, block);
        }
    }

    fn j_all(c: &mut Cpu, slot: u32, vals: [u64; 4]) {
        for (i, v) in vals.into_iter().enumerate() {
            journal(c, slot, i as u32, v);
        }
    }

    // --- Miss dispatcher for virtual calls. ---------------------------------------------------

    fn miss_dispatch(c: &mut Cpu, target: u32) {
        fakes::fake_call(c, target);
        match target {
            T_RET_VALUE => {
                c.g[V0][0] = c.bus.read64(CFG + CFG_RET);
            }
            T_MUTATE_RET => {
                let addr = c.bus.read32(CFG + CFG_MUT_ADDR);
                if addr != 0 {
                    let val = c.bus.read32(CFG + CFG_MUT_VAL);
                    store32(c, addr, val);
                }
                c.g[V0][0] = c.bus.read64(CFG + CFG_RET);
            }
            T_UNWIND => {
                c.pc = 0xdead_0000;
            }
            T_ARGJ => {
                let regs = [A0, A1, A2, A3, T0];
                for (i, r) in regs.into_iter().enumerate() {
                    let v = c.g[r][0];
                    journal(c, J_MISS_V39, i as u32, v);
                }
                c.g[V0][0] = c.bus.read64(CFG + CFG_RET);
            }
            T_V40_FIRST => {
                let regs = [A0, A1, A2, A3];
                for (i, r) in regs.into_iter().enumerate() {
                    let v = c.g[r][0];
                    journal(c, J_MISS_V40_FIRST, i as u32, v);
                }
                let addr = c.bus.read32(CFG + CFG_MUT_ADDR);
                if addr != 0 {
                    let val = c.bus.read32(CFG + CFG_MUT_VAL);
                    store32(c, addr, val);
                }
                c.g[V0][0] = 0;
            }
            T_V40_THIRD | T_V40_THIRD2 => {
                let a0 = c.g[A0][0];
                let a1 = c.g[A1][0];
                journal(c, J_MISS_V40_THIRD, 0, a0);
                journal(c, J_MISS_V40_THIRD, 1, a1);
                c.g[V0][0] = c.bus.read64(CFG + CFG_RET);
            }
            T_POS1 | T_POS2 | T_POS_TOGGLE => {
                if target != T_POS2 {
                    let new_vt = c.bus.read32(CFG + CFG_NEW_VT);
                    if new_vt != 0 {
                        let self_addr = c.bus.read32(CFG + CFG_SELF_ADDR);
                        c.bus.write32(self_addr.wrapping_add(OBJ_VTABLE), new_vt);
                    }
                }
                let ret = match target {
                    T_POS1 => c.bus.read64(CFG + CFG_POS1),
                    T_POS2 => c.bus.read64(CFG + CFG_POS2),
                    _ => {
                        let n = c.bus.read32(CFG + CFG_POS_COUNT);
                        c.bus.write32(CFG + CFG_POS_COUNT, n.wrapping_add(1));
                        if n == 0 {
                            c.bus.read64(CFG + CFG_POS1)
                        } else {
                            c.bus.read64(CFG + CFG_POS2)
                        }
                    }
                };
                c.g[V0][0] = ret;
            }
            T_NOTIFY_A | T_NOTIFY_B => {
                let a0 = c.g[A0][0];
                journal(c, J_MISS_NOTIFY, 0, a0);
                c.g[V0][0] = c.bus.read64(CFG + CFG_RET);
            }
            T_R_KIND => c.g[V0][0] = c.bus.read64(CFG + CFG_R_KIND),
            T_R_OWN => c.g[V0][0] = c.bus.read64(CFG + CFG_R_OWN),
            T_R_BOUNDS => c.g[V0][0] = c.bus.read64(CFG + CFG_R_BOUNDS),
            T_R_TEST => c.g[V0][0] = c.bus.read64(CFG + CFG_R_TEST),
            T_R_HAS => c.g[V0][0] = c.bus.read64(CFG + CFG_R_HAS),
            T_R_OWNM => c.g[V0][0] = c.bus.read64(CFG + CFG_R_OWNM),
            T_R_MATRIX => c.g[V0][0] = c.bus.read64(CFG + CFG_R_MATRIX),
            T_R_VIEW => {
                // The whole view matrix: a buffer too short for it runs into the caller's stack.
                let out = c.g[A0][0] as u32;
                for i in 0..0x10u32 {
                    c.bus.write32(out.wrapping_add(4 * i), 0x5e1e_0000 + i);
                }
            }
            T_R_DRAW => {
                for (i, r) in [A0, A1, A2, A3, T0, T1, T2].into_iter().enumerate() {
                    let v = c.g[r][0];
                    journal(c, J_DRAW, i as u32, v);
                }
            }
            _ => {}
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.hooks.miss = miss_dispatch;
        c.bus.write64(RESULT, 0);
        for i in 0..0x100u32 {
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

    // --- ModObj_Render. ------------------------------------------------------------------------
    // Branches (by seed): layer off (0xff always on; layer mode != 6; pass mode != 3; negative
    // pass index); no block, block without implementation, implementation kind 7 or not (0x2000);
    // model flag bit 2 clear; hidden; own bounds (slot 0x160) zero (model box into min/max quads,
    // slot-43 view matrix) or non-zero (slot 0x168 bounds, `+0x10` second argument); camera test
    // answer 0 / 1 (culled) / 2 / a noncanonical 64-bit lane (0x20 flag); occluded (box case);
    // own matrix slot (identity plus own pointer) or plain matrix; block with/without UV scroll
    // (0x2) and with/without the extra part (+8, else the model's +0x94). The block's render and
    // the UV matrix call each put another block with another part into the object on some seeds.
    // The draw's arguments are journaled; the UV matrix is a scripted value, no address.

    pair_void!(
        old_render,
        new_render,
        ssx3_ee::s11::f_00356298__generated,
        a_mod_obj_render
    );

    #[test]
    fn mod_obj_render_boundary() {
        const MODEL: u32 = F + 0x8000;
        const LAYER_PP: u32 = F + 0x8100;
        const LTABLE: u32 = F + 0x8200;
        const GFX: u32 = F + 0x9000;
        const CAMVT: u32 = F + 0xa200;
        const UVOBJ: u32 = F + 0xa600;
        const PART: u32 = F + 0xa700;
        const OBJ_VT: u32 = F + 0xa800;
        const IMP_VT: u32 = F + 0xa900;
        fakes::boundary(old_render, new_render, 768, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_6298);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, BLOCK, 0x20 / 4);
            fill(c, &mut r, NODE, 0x10 / 4);
            fill(c, &mut r, MODEL, 0x100 / 4);
            fill(c, &mut r, PART, 0x40 / 4);
            fill(c, &mut r, UVOBJ, 0x40 / 4);
            for i in 0..0x140u32 {
                put32(c, LTABLE + 4 * i, r.next_u32() & 7);
            }
            let gp = c.g[GP][0] as u32;
            put32(c, gp + 0x16c8, LAYER_PP);
            put32(c, LAYER_PP, LTABLE);
            hold_live::<World>(c, LAYER_PP);
            put32(c, gp + 0x2a90, GFX);
            put32(c, GFX + 0x10d8, CAMVT);
            // Layer and pass switches.
            let (layer, layer_mode, pass, pass_mode) = match seed % 6 {
                0 => (0xffu8, 6, 1i16, 3),
                1 => (2, 5, 1, 3),
                2 => (2, 6, 1, 4),
                3 => (2, 6, -1, 3),
                _ => (2, 6, 1, 3),
            };
            c.bus.write8(MODEL + MODEL_LAYER, layer);
            c.bus.write16(MODEL + MODEL_PASS, pass as u16);
            put32(c, LTABLE + (2 << 3) + 0x24, layer_mode);
            put32(c, LTABLE + (0x3f0 + 0x18 * 1), pass_mode);
            put32(c, LTABLE + (0x3f0 - 0x18), pass_mode);
            let flags = if seed % 9 == 0 {
                0
            } else {
                4 | (r.next_u32() & !4)
            };
            put32(c, MODEL + MODEL_FLAGS, flags);
            put32(c, SELF + OBJ_INSTANCE, MODEL);
            let hidden = match seed % 11 {
                0 => 1,
                1 => 0x8000_0000,
                2 => 3,
                _ => 0,
            };
            put32(c, SELF + OBJ_HIDDEN, hidden);
            put32(c, SELF + OBJ_ALPHA, r.f32(1.0));
            put32(c, SELF + OBJ_VTABLE, OBJ_VT);
            // Modifier block: implementation (kind 7 or not), UV scroll, extra part.
            put32(c, SELF + OBJ_BLOCK, if seed % 7 == 0 { 0 } else { BLOCK });
            put32(c, BLOCK, if (seed / 3) % 3 == 0 { 0 } else { NODE });
            put32(
                c,
                BLOCK + BLOCK_UV_SCROLL,
                if (seed / 2) % 3 == 0 { UVOBJ } else { 0 },
            );
            put32(
                c,
                BLOCK + BLOCK_EXTRA,
                if (seed / 5) % 3 == 0 { PART } else { 0 },
            );
            put32(c, BLOCK2, NODE);
            put32(c, BLOCK2 + BLOCK_UV_SCROLL, UVOBJ + 0x40);
            put32(c, BLOCK2 + BLOCK_EXTRA, PART + 0x40);
            let after_render = if r.next_u32() % 3 == 0 { BLOCK2 } else { 0 };
            put32(c, CFG + CFG_R_BLOCK_RENDER, after_render);
            let after_uv = match r.next_u32() % 3 {
                0 => 0,
                _ if after_render != 0 => BLOCK,
                _ => BLOCK2,
            };
            put32(c, CFG + CFG_R_BLOCK_UV, after_uv);
            let faded = if r.next_u32() % 2 == 0 { 0 } else { r.f32(1.0) };
            put32(c, CFG + CFG_R_ALPHA_UV, faded);
            put32(c, NODE, IMP_VT);
            put_slot(c, IMP_VT, SLOT_IMPL_KIND, delta_for(seed, &mut r), T_R_KIND);
            put64(
                c,
                CFG + CFG_R_KIND,
                if seed % 2 == 0 {
                    7
                } else {
                    0xdead_beef_0000_0007
                },
            );
            // Object slots.
            put_slot(
                c,
                OBJ_VT,
                SLOT_OWN_BOUNDS,
                delta_for(seed + 1, &mut r),
                T_R_OWN,
            );
            put_slot(
                c,
                OBJ_VT,
                SLOT_GET_BOUNDS,
                delta_for(seed + 2, &mut r),
                T_R_BOUNDS,
            );
            put_slot(
                c,
                OBJ_VT,
                SLOT_HAS_OWN_MATRIX,
                delta_for(seed + 3, &mut r),
                T_R_HAS,
            );
            put_slot(
                c,
                OBJ_VT,
                SLOT_GET_OWN_MATRIX,
                delta_for(seed + 4, &mut r),
                T_R_OWNM,
            );
            put_slot(
                c,
                OBJ_VT,
                SLOT_GET_MATRIX,
                delta_for(seed + 5, &mut r),
                T_R_MATRIX,
            );
            let own = if (seed / 2) % 2 == 0 {
                0
            } else {
                high_bits(&mut r, seed) | (F + 0xaa00) as u64
            };
            put64(c, CFG + CFG_R_OWN, own);
            put64(
                c,
                CFG + CFG_R_BOUNDS,
                high_bits(&mut r, seed + 1) | (F + 0xaa00) as u64,
            );
            put64(
                c,
                CFG + CFG_R_HAS,
                if seed % 3 == 0 { full64(&mut r) | 1 } else { 0 },
            );
            put64(c, CFG + CFG_R_OWNM, full64(&mut r));
            put64(c, CFG + CFG_R_MATRIX, full64(&mut r));
            put64(
                c,
                CFG + CFG_R_OCC,
                if (seed / 3) % 2 == 0 {
                    0
                } else {
                    full64(&mut r) | 1
                },
            );
            put64(c, CFG + CFG_R_UV, full64(&mut r));
            let test = match (seed / 4) % 4 {
                0 => 0,
                1 => 1,
                2 => 2,
                _ => 0xdead_beef_0000_0001,
            };
            put64(c, CFG + CFG_R_TEST, test);
            // Camera slots: view getter (0x158), cull test (0x2e8/0x2ec), draw (0x2f8).
            put_slot(
                c,
                CAMVT,
                CAM_VIEW_SLOT,
                delta_for(seed + 6, &mut r),
                T_R_VIEW,
            );
            put_slot(
                c,
                CAMVT,
                CAM_TEST_DELTA,
                delta_for(seed + 7, &mut r),
                T_R_TEST,
            );
            put_slot(
                c,
                CAMVT,
                CAM_DRAW_SLOT,
                delta_for(seed + 8, &mut r),
                T_R_DRAW,
            );
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            maybe_stale::<ModPart>(c, &mut r, SELF);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK2);
        });
    }

    // --- ModObj_v14. -------------------------------------------------------------------------
    // Branches: no block -> 1; block with null node -> 1; node virtual call returning whole
    // 64-bit values (incl. non-canonical high words) and unwinding early.

    pair_u64!(
        old_v14,
        new_v14,
        ssx3_ee::s11::f_00355420__generated,
        a_mod_obj_v14
    );

    #[test]
    fn mod_obj_v14_boundary() {
        fakes::boundary(old_v14, new_v14, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_5420);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, BLOCK, 0x10 / 4);
            fill(c, &mut r, NODE, 0x10 / 4);
            fill(c, &mut r, VT, 0x60 / 4);
            put64(c, CFG + CFG_RET, full64(&mut r));
            let mode = seed % 6;
            if mode == 0 {
                put32(c, SELF + OBJ_BLOCK, 0);
            } else {
                put32(c, SELF + OBJ_BLOCK, BLOCK);
                if mode == 1 {
                    put32(c, BLOCK, 0);
                } else {
                    put32(c, BLOCK, NODE);
                    put32(c, NODE, VT);
                    let target = if seed % 7 == 0 { T_UNWIND } else { T_RET_VALUE };
                    put_slot(c, VT, SLOT_V14_DELTA, delta_for(seed, &mut r), target);
                }
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            maybe_stale::<ModPart>(c, &mut r, SELF);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK);
        });
    }

    // --- ModObj_SetTexFlipModifier. ----------------------------------------------------------
    // Branches: block present -> free tex-flip then store; block absent -> create block then
    // store; fake unwinds on the free/create call.

    pair_u64!(
        old_set_tex,
        new_set_tex,
        ssx3_ee::s11::f_003555a8__generated,
        a_mod_obj_set_tex_flip_modifier
    );

    #[test]
    fn mod_obj_set_tex_flip_modifier_boundary() {
        fakes::boundary(old_set_tex, new_set_tex, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_55a8);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, BLOCK, 0x20 / 4);
            let has_block = seed % 2 == 0;
            put32(c, SELF + OBJ_BLOCK, if has_block { BLOCK } else { 0 });
            put32(c, CFG + CFG_BLOCK, BLOCK);
            put32(c, CFG + CFG_UNWIND, if seed % 7 == 0 { 1 } else { 0 });
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | POS as u64;
            maybe_stale::<ModPart>(c, &mut r, SELF);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK);
        });
    }

    // --- ModObj_SetBoostModifier. ------------------------------------------------------------
    // Branches: block present -> free boost then store at +0xc; block absent -> create block
    // then store; fake unwinds on the free/create call.

    pair_u64!(
        old_set_boost,
        new_set_boost,
        ssx3_ee::s11::f_00355600__generated,
        a_mod_obj_set_boost_modifier
    );

    #[test]
    fn mod_obj_set_boost_modifier_boundary() {
        fakes::boundary(old_set_boost, new_set_boost, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_5600);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, BLOCK, 0x20 / 4);
            let has_block = seed % 2 == 0;
            put32(c, SELF + OBJ_BLOCK, if has_block { BLOCK } else { 0 });
            put32(c, CFG + CFG_BLOCK, BLOCK);
            put32(c, CFG + CFG_UNWIND, if seed % 7 == 0 { 1 } else { 0 });
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | POS as u64;
            maybe_stale::<ModPart>(c, &mut r, SELF);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK);
        });
    }

    // --- ModObj_SetRailModifier. -------------------------------------------------------------
    // Branches: block present -> push only; block absent -> create then push; create unwinds.

    pair_void!(
        old_set_rail,
        new_set_rail,
        ssx3_ee::s11::f_003556a8__generated,
        a_mod_obj_set_rail_modifier
    );

    #[test]
    fn mod_obj_set_rail_modifier_boundary() {
        fakes::boundary(old_set_rail, new_set_rail, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_56a8);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, BLOCK, 0x40 / 4);
            let has_block = seed % 2 == 0;
            put32(c, SELF + OBJ_BLOCK, if has_block { BLOCK } else { 0 });
            put32(c, CFG + CFG_BLOCK, BLOCK);
            put32(c, CFG + CFG_UNWIND, if seed % 9 == 0 { 1 } else { 0 });
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | POS as u64;
            maybe_stale::<ModPart>(c, &mut r, SELF);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK);
        });
    }

    // --- ModObj_v40. -------------------------------------------------------------------------
    // Branches: no block, block with null object, first virtual call with/without block reload,
    // second call to ModObj_CallSlot7, third virtual call returning zero or non-zero (whole 64),
    // timer positive (returned whole), timer non-positive with global frame delta negative/zero/
    // positive (half rounded toward zero), RunScriptEvent arguments/return, and unwinding.

    pair_u64!(
        old_v40,
        new_v40,
        ssx3_ee::s11::f_00355770__generated,
        a_mod_obj_v40
    );

    #[test]
    fn mod_obj_v40_boundary() {
        fakes::boundary(old_v40, new_v40, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_5770);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, BLOCK, 0x20 / 4);
            fill(c, &mut r, BLOCK2, 0x20 / 4);
            fill(c, &mut r, NODE, 0x10 / 4);
            fill(c, &mut r, NODE2, 0x10 / 4);
            fill(c, &mut r, VT, 0x60 / 4);
            fill(c, &mut r, VT2, 0x60 / 4);
            fill(c, &mut r, CONFIG, 0x20 / 4);
            put32(c, GAME_GP + GP_FRAME_DELTA_PTR, CONFIG);
            put32(c, CONFIG + FRAME_DELTA, r.next_u32());
            put64(c, CFG + CFG_ALLOC_RET, full64(&mut r));
            put64(c, CFG + CFG_CALLSLOT_RET, full64(&mut r));
            put64(c, CFG + CFG_RUNSCRIPT_RET, full64(&mut r));
            put64(
                c,
                CFG + CFG_RET,
                match seed % 4 {
                    0 => 0,
                    1 => 0xdead_beef_0000_0000,
                    2 => 1,
                    _ => full64(&mut r),
                },
            );
            let timer_word = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000,
                3 => 0xffff_ffff,
                _ => (r.next_u32() & 0x7fff_ffff).wrapping_add(1),
            };
            put32(c, SELF + OBJ_TIMER, timer_word);
            put32(c, SELF + OBJ_BLOCK, if seed % 5 == 0 { 0 } else { BLOCK });
            put32(c, BLOCK, if seed % 5 == 1 { 0 } else { NODE });
            put32(c, NODE, VT);
            let first_delta = delta_for(seed, &mut r);
            let first_target = if seed % 11 == 0 {
                T_UNWIND
            } else {
                T_V40_FIRST
            };
            put_slot(c, VT, SLOT_V40_FIRST_DELTA, first_delta, first_target);
            // Slot 9 of the second-stage object.
            let second_delta = delta_for(seed / 2, &mut r);
            put_slot(c, VT, SLOT_V40_SECOND_DELTA, second_delta, T_V40_THIRD);
            if seed % 3 == 0 {
                put32(c, BLOCK2, NODE2);
                put32(c, NODE2, VT2);
                put_slot(c, VT2, SLOT_V40_SECOND_DELTA, second_delta, T_V40_THIRD);
                put32(c, CFG + CFG_MUT_ADDR, SELF + OBJ_BLOCK);
                put32(c, CFG + CFG_MUT_VAL, BLOCK2);
                if seed % 4 == 1 {
                    put32(c, CFG + CFG_MUT_ADDR2, VT2 + SLOT_V40_SECOND_FN);
                    put32(c, CFG + CFG_MUT_VAL2, T_V40_THIRD2);
                } else if seed % 4 == 2 {
                    put32(c, BLOCK3, NODE3);
                    put32(c, CFG + CFG_MUT_ADDR2, SELF + OBJ_BLOCK);
                    put32(c, CFG + CFG_MUT_VAL2, BLOCK3);
                }
            } else if seed % 4 == 1 {
                put32(c, CFG + CFG_MUT_ADDR2, VT + SLOT_V40_SECOND_FN);
                put32(c, CFG + CFG_MUT_VAL2, T_V40_THIRD2);
            } else if seed % 4 == 2 {
                put32(c, BLOCK3, NODE3);
                put32(c, CFG + CFG_MUT_ADDR2, SELF + OBJ_BLOCK);
                put32(c, CFG + CFG_MUT_VAL2, BLOCK3);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<ModPart>(c, &mut r, SELF);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK2);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK3);
        });
    }

    // --- ModObj_v41. -------------------------------------------------------------------------
    // Branches: straight-line leaf; frame delta word 0/1/-1/0x80000000/random and seconds bits
    // edge/zero/normal/random, converting both signs through the PS2 float helpers.

    pair_void!(
        old_v41,
        new_v41,
        ssx3_ee::s11::f_00355858__generated,
        a_mod_obj_v41
    );

    #[test]
    fn mod_obj_v41_boundary() {
        fakes::boundary_mapped(
            old_v41,
            new_v41,
            60,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_5858);
                fill(c, &mut r, SELF, 0x40 / 4);
                fill(c, &mut r, CONFIG, 0x20 / 4);
                let word = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put32(c, CONFIG + FRAME_DELTA, word);
                put32(c, GAME_GP + GP_FRAME_DELTA_PTR, CONFIG);
                c.f[12] = match seed % 4 {
                    0 => r.edge_f32(),
                    1 => 0,
                    2 => 0x3f80_0000,
                    _ => r.next_u32(),
                };
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                maybe_stale::<ModPart>(c, &mut r, SELF);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ModObj_AddPositionModifier. ---------------------------------------------------------
    // Branches: straight-line alloc/ctor/set; alloc unwinds.

    pair_void!(
        old_add_position,
        new_add_position,
        ssx3_ee::s11::f_003558b8__generated,
        a_mod_obj_add_position_modifier
    );

    #[test]
    fn mod_obj_add_position_modifier_boundary() {
        fakes::boundary(old_add_position, new_add_position, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_58b8);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, POS, 0x40 / 4);
            put64(c, CFG + CFG_ALLOC_RET, full64(&mut r));
            put64(c, CFG + CFG_CTOR_RET, full64(&mut r));
            put32(c, CFG + CFG_UNWIND, if seed % 11 == 0 { 1 } else { 0 });
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | POS as u64;
        });
    }

    // --- ModObj_AddParentModifier. -----------------------------------------------------------
    // Branches: straight-line alloc/ctor/set forwarding four whole lanes; alloc unwinds.

    pair_void!(
        old_add_parent,
        new_add_parent,
        ssx3_ee::s11::f_00355978__generated,
        a_mod_obj_add_parent_modifier
    );

    #[test]
    fn mod_obj_add_parent_modifier_boundary() {
        fakes::boundary(old_add_parent, new_add_parent, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_5978);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, POS, 0x40 / 4);
            put64(c, CFG + CFG_ALLOC_RET, full64(&mut r));
            put64(c, CFG + CFG_CTOR_RET, full64(&mut r));
            put32(c, CFG + CFG_UNWIND, if seed % 11 == 0 { 1 } else { 0 });
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = high_bits(&mut r, seed / 3) | POS as u64;
        });
    }

    // --- ModObj_AddMagnetModifier. -----------------------------------------------------------
    // Branches: straight-line alloc/ctor/set; the allocation fake clobbers f12/f13, so the
    // restoration of both incoming floats before the constructor call is checked; alloc unwinds.

    pair_void!(
        old_add_magnet,
        new_add_magnet,
        ssx3_ee::s11::f_003559f8__generated,
        a_mod_obj_add_magnet_modifier
    );

    #[test]
    fn mod_obj_add_magnet_modifier_boundary() {
        fakes::boundary(old_add_magnet, new_add_magnet, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_59f8);
            fill(c, &mut r, SELF, 0x40 / 4);
            put32(
                c,
                SELF + OBJ_INSTANCE,
                match seed % 3 {
                    0 => 0x8000_0001,
                    1 => INSTANCE,
                    _ => r.next_u32() | 0x8000_0000,
                },
            );
            put64(c, CFG + CFG_ALLOC_RET, full64(&mut r));
            put64(c, CFG + CFG_CTOR_RET, full64(&mut r));
            put32(c, CFG + CFG_UNWIND, if seed % 11 == 0 { 1 } else { 0 });
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
        });
    }

    // --- ModObj_AddAvaSplineModifier. --------------------------------------------------------
    // Branches: global active flag set -> no calls; clear -> alloc/ctor/set; alloc unwinds.

    pair_void!(
        old_add_ava,
        new_add_ava,
        ssx3_ee::s11::f_00355a78__generated,
        a_mod_obj_add_ava_spline_modifier
    );

    #[test]
    fn mod_obj_add_ava_spline_modifier_boundary() {
        fakes::boundary(old_add_ava, new_add_ava, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_5a78);
            fill(c, &mut r, SELF, 0x40 / 4);
            put32(
                c,
                GAME_GP + GP_AVA_SPLINE_ACTIVE,
                if seed % 3 == 0 { 1 } else { 0 },
            );
            put32(
                c,
                SELF + OBJ_INSTANCE,
                match seed % 3 {
                    0 => 0x8000_0001,
                    _ => INSTANCE | (r.next_u32() & 3),
                },
            );
            put64(c, CFG + CFG_ALLOC_RET, full64(&mut r));
            put64(c, CFG + CFG_CTOR_RET, full64(&mut r));
            put32(c, CFG + CFG_UNWIND, if seed % 11 == 0 { 1 } else { 0 });
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        });
    }

    // --- ModObj_AddTexFlipModifier. ----------------------------------------------------------
    // Branches: straight-line alloc/ctor/set; alloc unwinds.

    pair_void!(
        old_add_tex,
        new_add_tex,
        ssx3_ee::s11::f_00355bf0__generated,
        a_mod_obj_add_tex_flip_modifier
    );

    #[test]
    fn mod_obj_add_tex_flip_modifier_boundary() {
        fakes::boundary(old_add_tex, new_add_tex, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_5bf0);
            fill(c, &mut r, SELF, 0x40 / 4);
            put32(
                c,
                SELF + OBJ_INSTANCE,
                match seed % 2 {
                    0 => 0x8000_0001,
                    _ => INSTANCE,
                },
            );
            put64(c, CFG + CFG_ALLOC_RET, full64(&mut r));
            put64(c, CFG + CFG_CTOR_RET, full64(&mut r));
            put64(c, CFG + CFG_SMALL_RET, full64(&mut r));
            put32(c, CFG + CFG_UNWIND, if seed % 11 == 0 { 1 } else { 0 });
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | POS as u64;
        });
    }

    // --- ModObj_AddBoostModifier. ------------------------------------------------------------
    // Branches: straight-line alloc/ctor/set; alloc unwinds.

    pair_void!(
        old_add_boost,
        new_add_boost,
        ssx3_ee::s11::f_00355c50__generated,
        a_mod_obj_add_boost_modifier
    );

    #[test]
    fn mod_obj_add_boost_modifier_boundary() {
        fakes::boundary(old_add_boost, new_add_boost, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_5c50);
            fill(c, &mut r, SELF, 0x40 / 4);
            put32(
                c,
                SELF + OBJ_INSTANCE,
                match seed % 2 {
                    0 => 0x8000_0001,
                    _ => INSTANCE,
                },
            );
            put64(c, CFG + CFG_ALLOC_RET, full64(&mut r));
            put64(c, CFG + CFG_CTOR_RET, full64(&mut r));
            put64(c, CFG + CFG_SMALL_RET, full64(&mut r));
            put32(c, CFG + CFG_UNWIND, if seed % 11 == 0 { 1 } else { 0 });
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | POS as u64;
        });
    }

    // --- ModObj_AddRollerModifier. -----------------------------------------------------------
    // Branches: straight-line alloc/ctor/set forwarding four whole lanes; alloc unwinds.

    pair_void!(
        old_add_roller,
        new_add_roller,
        ssx3_ee::s11::f_00355db8__generated,
        a_mod_obj_add_roller_modifier
    );

    #[test]
    fn mod_obj_add_roller_modifier_boundary() {
        fakes::boundary(old_add_roller, new_add_roller, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_5db8);
            fill(c, &mut r, SELF, 0x40 / 4);
            put64(c, CFG + CFG_ALLOC_RET, full64(&mut r));
            put64(c, CFG + CFG_CTOR_RET, full64(&mut r));
            put32(c, CFG + CFG_UNWIND, if seed % 11 == 0 { 1 } else { 0 });
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- ModObj_v50. -------------------------------------------------------------------------
    // Branches: no block, block without implementation, full bounds/radius/position/notify path;
    // object's own v-table is replaced by the first position call (re-read for the second slot);
    // the implementation v-table is replaced by SpatialHash_Update (re-read for the notify
    // call); GetTransformBounds returns a bounds pointer whose old box is snapshotted before the
    // radius call; SpatialHash_Update journals both box pointers' 0x20 bytes, the nash/object
    // whole lanes, and World_GetNash sees zero argument lanes.

    pair_void!(
        old_v50,
        new_v50,
        ssx3_ee::s11::f_003568b0__generated,
        a_mod_obj_v50
    );

    #[test]
    fn mod_obj_v50_boundary() {
        fakes::boundary(old_v50, new_v50, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_68b0);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, BLOCK, 0x20 / 4);
            fill(c, &mut r, OLD_BOX, 0x20 / 4);
            fill(c, &mut r, POS, 0x60 / 4);
            fill(c, &mut r, POS2, 0x60 / 4);
            fill(c, &mut r, VT, 0x100 / 4);
            fill(c, &mut r, VT2, 0x100 / 4);
            fill(c, &mut r, POS + POSITION_CORNER, 0x10 / 4);
            fill(c, &mut r, POS2 + POSITION_CORNER, 0x10 / 4);
            put64(c, CFG + CFG_BOUNDS_RET, OLD_BOX as u64);
            put64(c, CFG + CFG_NASH_RET, full64(&mut r));
            put64(c, CFG + CFG_POS1, POS as u64);
            put64(c, CFG + CFG_POS2, POS2 as u64);
            put64(c, CFG + CFG_RET, full64(&mut r));
            put32(c, CFG + CFG_RADIUS_BITS, r.edge_f32());
            put32(c, CFG + CFG_SELF_ADDR, SELF);
            put32(c, SELF + OBJ_VTABLE, VT);
            put32(c, SELF + OBJ_BLOCK, if seed % 5 == 0 { 0 } else { BLOCK });
            put32(c, BLOCK, if seed % 5 == 1 { 0 } else { INSTANCE });
            put32(
                c,
                SELF + OBJ_INSTANCE,
                match seed % 3 {
                    0 => 0x8000_0001,
                    1 => INSTANCE,
                    _ => r.next_u32() | 0x8000_0000,
                },
            );
            if seed % 4 == 0 {
                put_slot(c, VT, SLOT_POS_DELTA, delta_for(seed, &mut r), T_POS1);
                put_slot(c, VT2, SLOT_POS_DELTA, delta_for(seed / 2, &mut r), T_POS2);
                put32(c, CFG + CFG_NEW_VT, VT2);
            } else {
                put_slot(c, VT, SLOT_POS_DELTA, delta_for(seed, &mut r), T_POS_TOGGLE);
            }
            // Notify slot is on the implementation's own v-table (VT / VT2 overwritten above
            // only if they are the self v-table; use a separate table here).
            let imp_vt = F + 0x4000;
            let imp_vt2 = F + 0x4100;
            fill(c, &mut r, imp_vt, 0x100 / 4);
            fill(c, &mut r, imp_vt2, 0x100 / 4);
            put_slot(
                c,
                imp_vt,
                SLOT_POS_DELTA,
                delta_for(seed / 3, &mut r),
                T_NOTIFY_A,
            );
            put_slot(
                c,
                imp_vt2,
                SLOT_POS_DELTA,
                delta_for(seed / 5, &mut r),
                T_NOTIFY_B,
            );
            put32(c, INSTANCE, imp_vt);
            if seed % 3 == 0 {
                put32(c, CFG + CFG_MUT_ADDR, INSTANCE);
                put32(c, CFG + CFG_MUT_VAL, imp_vt2);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            maybe_stale::<ModPart>(c, &mut r, SELF);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK);
            // The old box as a transform modifier's typed box: adopted on half the seeds.
            if seed % 2 == 1 {
                crate::difftest::adopt_stale::<ssx3_game_base::obj_node::BoundBox>(c, OLD_BOX);
            }
        });
    }

    // --- ModObj_v39. -------------------------------------------------------------------------
    // Branches: no block / null node -> 0; virtual slot with four incoming lanes (a1..a3, t0)
    // journaled and whole-64 return; unwinding.

    pair_u64!(
        old_v39,
        new_v39,
        ssx3_ee::s11::f_00356a70__generated,
        a_mod_obj_v39
    );

    #[test]
    fn mod_obj_v39_boundary() {
        fakes::boundary(old_v39, new_v39, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_6a70);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, BLOCK, 0x10 / 4);
            fill(c, &mut r, NODE, 0x10 / 4);
            fill(c, &mut r, VT, 0x100 / 4);
            put64(c, CFG + CFG_RET, full64(&mut r));
            match seed % 6 {
                0 => put32(c, SELF + OBJ_BLOCK, 0),
                1 => {
                    put32(c, SELF + OBJ_BLOCK, BLOCK);
                    put32(c, BLOCK, 0);
                }
                _ => {
                    put32(c, SELF + OBJ_BLOCK, BLOCK);
                    put32(c, BLOCK, NODE);
                    put32(c, NODE, VT);
                    let target = if seed % 7 == 0 { T_UNWIND } else { T_ARGJ };
                    put_slot(c, VT, SLOT_V39_DELTA, delta_for(seed, &mut r), target);
                }
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = full64(&mut r);
            maybe_stale::<ModPart>(c, &mut r, SELF);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK);
        });
    }

    // --- ModObj_v43. -------------------------------------------------------------------------
    // Branches: no block -> no call; block -> forward (block, a1, a2) whole lanes journaled.

    pair_void!(
        old_v43,
        new_v43,
        ssx3_ee::s11::f_00356ab8__generated,
        a_mod_obj_v43
    );

    #[test]
    fn mod_obj_v43_boundary() {
        fakes::boundary(old_v43, new_v43, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_6ab8);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, BLOCK, 0x10 / 4);
            put32(c, SELF + OBJ_BLOCK, if seed % 4 == 0 { 0 } else { BLOCK });
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<ModPart>(c, &mut r, SELF);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK);
        });
    }

    // --- ModObj_v42. -------------------------------------------------------------------------
    // Branches: no block -> no call; block -> forward (block, a1) whole lanes journaled.

    pair_void!(
        old_v42,
        new_v42,
        ssx3_ee::s11::f_00356ae0__generated,
        a_mod_obj_v42
    );

    #[test]
    fn mod_obj_v42_boundary() {
        fakes::boundary(old_v42, new_v42, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_6ae0);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, BLOCK, 0x10 / 4);
            put32(c, SELF + OBJ_BLOCK, if seed % 4 == 0 { 0 } else { BLOCK });
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<ModPart>(c, &mut r, SELF);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK);
        });
    }

    // --- ModObj_v20. -------------------------------------------------------------------------
    // Branches: no block / null node -> 0; node slot 26 returning exact 2 (whole 64-bit compare),
    // dirty-low-2 non-canonical value, other value, and unwinding.

    pair_u64!(
        old_v20,
        new_v20,
        ssx3_ee::s11::f_00356bf0__generated,
        a_mod_obj_v20
    );

    #[test]
    fn mod_obj_v20_boundary() {
        fakes::boundary(old_v20, new_v20, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_6bf0);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, BLOCK, 0x10 / 4);
            fill(c, &mut r, NODE, 0x10 / 4);
            fill(c, &mut r, VT, 0x100 / 4);
            put64(
                c,
                CFG + CFG_RET,
                match seed % 5 {
                    0 => 2,
                    1 => 0xdead_beef_0000_0002,
                    2 => 1,
                    3 => 0,
                    _ => full64(&mut r),
                },
            );
            match seed % 6 {
                0 => put32(c, SELF + OBJ_BLOCK, 0),
                1 => {
                    put32(c, SELF + OBJ_BLOCK, BLOCK);
                    put32(c, BLOCK, 0);
                }
                _ => {
                    put32(c, SELF + OBJ_BLOCK, BLOCK);
                    put32(c, BLOCK, NODE);
                    put32(c, NODE, VT);
                    let target = if seed % 7 == 0 { T_UNWIND } else { T_RET_VALUE };
                    put_slot(c, VT, SLOT_NODE_DELTA, delta_for(seed, &mut r), target);
                }
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            maybe_stale::<ModPart>(c, &mut r, SELF);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK);
        });
    }

    // --- ModObj_v21. -------------------------------------------------------------------------
    // Branches: no block / null node -> 0; node slot 26 != 2 -> 0; == 2 -> re-read block/node and
    // call MultiSplineModifier_AddRef(node, a1) with both whole lanes journaled, returning its
    // whole 64-bit result.

    pair_u64!(
        old_v21,
        new_v21,
        ssx3_ee::s11::f_00356c48__generated,
        a_mod_obj_v21
    );

    #[test]
    fn mod_obj_v21_boundary() {
        fakes::boundary(old_v21, new_v21, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_6c48);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, BLOCK, 0x10 / 4);
            fill(c, &mut r, NODE, 0x10 / 4);
            fill(c, &mut r, BLOCK2, 0x10 / 4);
            fill(c, &mut r, NODE2, 0x10 / 4);
            fill(c, &mut r, VT, 0x100 / 4);
            put64(c, CFG + CFG_ADDREF_RET, full64(&mut r));
            put64(
                c,
                CFG + CFG_RET,
                match seed % 5 {
                    0 => 2,
                    1 => 0xdead_beef_0000_0002,
                    2 => 1,
                    3 => 0,
                    _ => full64(&mut r),
                },
            );
            put32(c, BLOCK2, NODE2);
            match seed % 6 {
                0 => put32(c, SELF + OBJ_BLOCK, 0),
                1 => {
                    put32(c, SELF + OBJ_BLOCK, BLOCK);
                    put32(c, BLOCK, 0);
                }
                _ => {
                    put32(c, SELF + OBJ_BLOCK, BLOCK);
                    put32(c, BLOCK, NODE);
                    put32(c, NODE, VT);
                    let target = if seed % 7 == 0 {
                        T_UNWIND
                    } else {
                        T_MUTATE_RET
                    };
                    put_slot(c, VT, SLOT_NODE_DELTA, delta_for(seed, &mut r), target);
                    if seed % 3 == 0 {
                        put32(c, CFG + CFG_MUT_ADDR, SELF + OBJ_BLOCK);
                        put32(c, CFG + CFG_MUT_VAL, BLOCK2);
                    } else if seed % 3 == 1 {
                        put32(c, CFG + CFG_MUT_ADDR, BLOCK);
                        put32(c, CFG + CFG_MUT_VAL, NODE2);
                    }
                }
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            maybe_stale::<ModPart>(c, &mut r, SELF);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK2);
        });
    }

    // --- ModObj_v23. -------------------------------------------------------------------------
    // Branches: no block / null node -> 0; node slot 26 != 2 -> 0; == 2 (whole 64-bit compare)
    // -> re-read block/node and return the sign-extended state word at node+0x34.

    pair_u64!(
        old_v23,
        new_v23,
        ssx3_ee::s11::f_00356d48__generated,
        a_mod_obj_v23
    );

    #[test]
    fn mod_obj_v23_boundary() {
        fakes::boundary(old_v23, new_v23, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_6d48);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, BLOCK, 0x10 / 4);
            fill(c, &mut r, NODE, 0x40 / 4);
            fill(c, &mut r, BLOCK2, 0x10 / 4);
            fill(c, &mut r, NODE2, 0x40 / 4);
            fill(c, &mut r, VT, 0x100 / 4);
            let state = match seed % 4 {
                0 => 0,
                1 => 0x8000_0001,
                2 => 0x7fff_ffff,
                _ => r.next_u32(),
            };
            put32(c, NODE + NODE_STATE, state);
            put32(c, NODE2 + NODE_STATE, state ^ 0x8000_0000);
            crate::difftest::adopt_stale::<MultiSplineModifier>(c, NODE);
            crate::difftest::adopt_stale::<MultiSplineModifier>(c, NODE2);
            put32(c, BLOCK2, NODE2);
            put64(
                c,
                CFG + CFG_RET,
                match seed % 5 {
                    0 => 2,
                    1 => 0xdead_beef_0000_0002,
                    2 => 1,
                    3 => 0,
                    _ => full64(&mut r),
                },
            );
            match seed % 6 {
                0 => put32(c, SELF + OBJ_BLOCK, 0),
                1 => {
                    put32(c, SELF + OBJ_BLOCK, BLOCK);
                    put32(c, BLOCK, 0);
                }
                _ => {
                    put32(c, SELF + OBJ_BLOCK, BLOCK);
                    put32(c, BLOCK, NODE);
                    put32(c, NODE, VT);
                    let target = if seed % 7 == 0 {
                        T_UNWIND
                    } else {
                        T_MUTATE_RET
                    };
                    put_slot(c, VT, SLOT_NODE_DELTA, delta_for(seed, &mut r), target);
                    if seed % 3 == 0 {
                        put32(c, CFG + CFG_MUT_ADDR, SELF + OBJ_BLOCK);
                        put32(c, CFG + CFG_MUT_VAL, BLOCK2);
                    } else if seed % 3 == 1 {
                        put32(c, CFG + CFG_MUT_ADDR, BLOCK);
                        put32(c, CFG + CFG_MUT_VAL, NODE2);
                    }
                }
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            maybe_stale::<ModPart>(c, &mut r, SELF);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK2);
        });
    }
}
