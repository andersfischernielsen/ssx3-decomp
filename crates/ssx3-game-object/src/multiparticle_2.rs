//! `multiparticle_2` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-multiparticle-2`): the spline-modifier constructor, the multi-particle
//! emitter allocator, the boost-modifier base constructor, the rail-manager enable/disable
//! setter, the animation-combo constructor/clock and the animation-delta constructor/clock.
//!
//! The objects stay in guest RAM at their real layouts and fields are reached through the named
//! offsets below. Calls into code that is still register-level stay `call_full` calls by address
//! with whole 64-bit argument lanes (same-unit calls included), so the call logs match the
//! generated bodies' and live argument lanes are forwarded unchanged.
//!
//! Floats: `SplineModifier_ctor`, `AnimCombo_ctor` and the two `AnimCombo_v15`/`AnimDelta_v15`
//! clock steps use [`FpuF32`] for their scalar `mul.s`/`div.s`/`add.s`/`sub.s`/`abs.s` and PS2
//! total-order comparisons, in the old operation order, so every value reaching RAM is
//! bit-exact. Raw float-bit copies (`sentinel`, `End`/`life` fields, `m_fAnimTime`, frame
//! times) are 32-bit copies. `MultiParticle_CreateEmitter`, `BoostModifier_BaseCtor_2`,
//! `RailMan_SetRailEnabled` and `AnimDelta_ctor_2` do no floating-point arithmetic.
//!
//! Not reproduced on purpose: cycle charges; guest stack frames and saved registers; the old
//! VU0/FPU register leftovers and condition bit; stale argument registers for callees that
//! ignore them (for example the incoming `a2`/`a3` of `SplineModifier_InitPath` and the
//! `a2` scratch of the unreachable `AnimDelta_v15` virtual branch); and event back-edge delivery
//! timing (native code charges no cycles, so the 60 Hz boundary fixtures never make an event
//! due). The unreachable `self+0x8 != 0` virtual-call branch inside `AnimDelta_v15`'s non-positive
//! velocity path is converted as in the old body but cannot be reached from the entry guard.
//! Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::multiparticle::{rail_node_box, rail_ref_part};
use crate::multiparticle_state::MultiParticle;
use crate::ps2f::{FpuF32, Vec4};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{
    MODIFIER_BOX_AT, adopt_box, node_flags, read_anim_node, read_anim_object, set_node_flags,
    with_anim_node, with_anim_object,
};
use ssx3_game_intersect::nash::{self, List};
use ssx3_game_intersect::transform_modifiers::{
    SPLINE_CURSOR_AT, SplineCursor, adopt_spline_modifier, read_cursor, read_spline_modifier,
    with_cursor, with_spline_modifier,
};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SPLINE_INIT_PATH: u32 = 0x0034_51c0;
const SPLINE_SET_SPEED: u32 = 0x0035_9688;
const AI_RAND_RANGE: u32 = 0x0031_7830;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const MEM_MAN_ALLOC: u32 = 0x0031_7d70;
const EMITTER_CREATE: u32 = 0x0037_0018;
const EMITTER_SET_TEMPLATE: u32 = 0x0037_05e0;
const RAIL_MAN_CTOR: u32 = 0x0035_84f0;
const RAIL_MAN_ENABLE: u32 = 0x0035_8998;
const RAIL_MAN_DISABLE: u32 = 0x0035_8780;
const WORLD_CELL_GET: u32 = 0x002d_1be0;
const ANIM_OBJECT_CTOR: u32 = 0x0034_1aa0;
const ANIM_OBJECT_CTOR_2: u32 = 0x0034_1c80;
const ANIM_OBJECT_V15: u32 = 0x0034_1d48;
const ANIM_OBJECT_FIRE_END: u32 = 0x0034_eba0;

// --- Guest data, gp-relative constants and field offsets. -------------------------------------

/// `D_0048F250`: the `cSplineModifier` vtable.
const SPLINE_MODIFIER_VTABLE: u32 = 0x0048_f250;
/// `D_004FF120`: the quad copied into both `sMpQuad` fields (`+0xb0`, `+0xc0`).
const SPLINE_QUAD_INIT: u32 = 0x004f_f120;

/// `gp`-relative constants (`gp - off`, except `GP_APP_MAN` which is `gp + off`).
const GP_DEG2RAD: u32 = 0x2a64;
const GP_RATE_SCALE: u32 = 0x2a7c;
const GP_LIFE_SCALE: u32 = 0x2a78;
const GP_SPEED_SCALE: u32 = 0x2a74;
const GP_APP_MAN: u32 = 0x2a74;
const GP_COMBO_SENTINEL: u32 = 0x2a70;
const GP_DELTA_SENTINEL: u32 = 0x2a6c;
const GP_ACTIVE_RAIL_MAN: u32 = 0xf50;

// `cSplineModifier`: the vtable word stays guest (`+0x00`); the cursor is at
// `SPLINE_CURSOR_AT`. `tAddSplineData` fields:
const DESC_PATH: u32 = 0x04;
const DESC_A: u32 = 0x08;
const DESC_B: u32 = 0x0c;
const DESC_SPEED: u32 = 0x10;
const DESC_ANGLE: u32 = 0x14;
const DESC_OVERRIDE: u32 = 0x18;
const DESC_JITTER: u32 = 0x1c;
const DESC_FLAG: u32 = 0x20;
const DESC_SCALE: u32 = 0x24;
const DESC_END: u32 = 0x28;

// `MultiParticle` fields used by `CreateEmitter`.
const MP_EMITTER_SIZE: u32 = 0x190;
const MP_REFS_TAG: u32 = 0x004a_4030;
const MP_EMITTER_TAG: u32 = 0x004a_4038;
const MP_TEMPLATE_SOURCE: u32 = 0x004f_f1a0;

// `cRailManNode` fields used by `SetRailEnabled`.
const RAIL_TABLE: u32 = 0x18;
const RAIL_SLOTS: u32 = 128;
/// The rail's particle part (count at `+0x20`, first node at `+0x24`) and a node's next link.
const RAIL_PART_COUNT: u32 = 0x20;
const RAIL_PART_FIRST: u32 = 0x24;
const RAIL_NODE_NEXT: u32 = 0x64;
const RAIL_MAN_SIZE: u32 = 0x218;
const RAIL_MAN_TAG: u32 = 0x004a_4048;

// `AnimObject` / `cAnimComboNode` fields.
const AC_SPEED: u32 = 0x00;
const AC_FIELD4: u32 = 0x04;
const AC_CURR2: u32 = 0x04;
const AC_RATE: u32 = 0x08;
const AC_TO2: u32 = 0x0c;
const AC_ACTIVE2: u32 = 0x14;
const AC_COMPLETE2: u32 = 0x15;
const AC_STOP: u32 = 0x16;
const AC_STOP_IN_PLACE: u32 = 0x17;
const AC_ANIM_OBJECT: u32 = 0x18;
/// The combo's `cAnimNode` (`AnimNodePart`) and node (`NodePart`) sit at these block offsets.
const AC_ANIM_NODE: u32 = 0x34;
const AC_NODE: u32 = 0x48;
const AC_VTABLE: u32 = 0x54;
const AC_INST_MODEL: u32 = 0x80;
const AC_XFORMS: u32 = 0x84;
const ANIM_COMBO_VTABLE: u32 = 0x0048_ec28;
const ANIM_XFORM_TAG: u32 = 0x0048_ea20;
const MODEL_ANIM_TIME: u32 = 0x14;
const AC_DESC_TO_TIME: u32 = 0x10;
const AC_DESC_FROM2: u32 = 0x28;
const AC_DESC_TO2: u32 = 0x2c;
const AC_DESC_SPEED2: u32 = 0x30;
const AC_DESC_STOP: u32 = 0x34;
const APP_TIMER_HZ: u32 = 0x10;

// `cAnimDeltaNode` / `cAnimObject` fields.
const DELTA_VTABLE: u32 = 0x3c;
const DELTA_VALUE: u32 = 0x6c;
/// The delta's `cAnimNode` (`AnimNodePart`); the node (`NodePart`) is at `DELTA_OBJ`.
const DELTA_ANIM_NODE: u32 = 0x1c;
const DELTA_OBJ: u32 = 0x30;
const DELTA_OWNER_SLOT: u32 = 0x110;
const DELTA_OWNER_SLOT_FN: u32 = 0x114;
const ANIM_DELTA_VTABLE: u32 = 0x0048_ea70;
const DELTA_CTOR_READ_OFF: u32 = 0x6c;

// Shared gcc 2.9x vtable slot layout and object fields.
const OBJ_VTABLE: u32 = 0x00;
const VSLOT_DELTA: u32 = 0x10;
const VSLOT_FN: u32 = 0x14;
const BOOST_VTABLE: u32 = 0x04;
const BOOST_BASE_VTABLE: u32 = 0x0049_13b8;
const VSLOT2_ARG: u32 = 4;
const RAIL_SLOT_STRIDE: u32 = 4;
const HUNDRED_F32_BITS: u32 = 0x42c8_0000;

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
fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    c.bus.write32(a, v.0);
}

#[inline]
fn rdq(c: &mut Cpu, a: u32) -> u128 {
    c.bus.read128(a)
}

#[inline]
fn gp_plus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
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

// --- SplineModifier_ctor (0x00359460). ---------------------------------------------------------

/// A float as the typed field holds it (the same bits).
#[inline]
fn bits(x: FpuF32) -> f32 {
    x.to_f32()
}

/// `cSplineModifier* cSplineModifier_ctor(SplineModifier* self, const tAddSplineData& desc)`
/// (0x359460): install the vtable (guest), adopt the modifier, its box (`+0x10`, a `BoundBox`)
/// and its cursor (the typed parts live from here on), reset the cursor, copy the descriptor's fields (the head tweak in radians,
/// the force scaled by 100, the force time), put the cursor on the path, set the speed, choose the
/// initial offset distance (0 or the path length, overridden by a non-zero descriptor value), add
/// a random jitter and clamp it to zero when negative or past the path length, copy the default
/// quad into the direction and its derivative, and return the whole incoming `self`. A null
/// `self` (an allocation that failed) is written through views, as the old body wrote it, and
/// nothing is adopted there.
pub fn spline_modifier_ctor(c: &mut Cpu, this_full: u64, desc_full: u64) -> R<u64> {
    let this = this_full as u32;
    let desc = desc_full as u32;
    c.sw(this, SPLINE_MODIFIER_VTABLE as u64);
    if this != 0 {
        adopt_spline_modifier(c, this);
        adopt_box(c, this.wrapping_add(MODIFIER_BOX_AT));
    }
    let cursor = this.wrapping_add(SPLINE_CURSOR_AT);
    with_cursor(c, cursor, SplineCursor::reset);
    with_spline_modifier(c, this, |m| m.radius = 0.0);

    let deg2rad_addr = gp_minus(c, GP_DEG2RAD);
    let deg2rad = rdf(c, deg2rad_addr);
    let sequence_type = rd32(c, desc.wrapping_add(DESC_A)) as i32;
    let orient_type = rd32(c, desc.wrapping_add(DESC_B)) as i32;
    let head_tweak = rdf(c, desc.wrapping_add(DESC_ANGLE)) * deg2rad;
    let force = rdf(c, desc.wrapping_add(DESC_SCALE)) * FpuF32(HUNDRED_F32_BITS);
    let force_time = rdf(c, desc.wrapping_add(DESC_END));
    with_spline_modifier(c, this, |m| {
        m.sequence_type = sequence_type;
        m.orient_type = orient_type;
        m.head_tweak = bits(head_tweak);
        m.force = bits(force);
        m.force_time = bits(force_time);
    });

    let path = c.lw(desc.wrapping_add(DESC_PATH));
    call_full(c, SPLINE_INIT_PATH, [sx(cursor), path, 0, 0, 0, 0, 0, 0])?;

    let speed = rdf(c, desc.wrapping_add(DESC_SPEED));
    c.f[12] = speed.0;
    call_full(c, SPLINE_SET_SPEED, [this_full, 0, 0, 0, 0, 0, 0, 0])?;

    let speed_now = rdf(c, desc.wrapping_add(DESC_SPEED));
    let initial = if FpuF32::ZERO.le(speed_now) {
        FpuF32::ZERO
    } else {
        read_cursor(c, cursor, SplineCursor::length)
    };
    let flag_word = rd32(c, desc.wrapping_add(DESC_FLAG));
    let override_f = rdf(c, desc.wrapping_add(DESC_OVERRIDE));
    with_spline_modifier(c, this, |m| {
        m.offset_distance = bits(initial);
        m.complete = 0;
        m.start = (flag_word != 0) as u32;
        if !FpuF32::ZERO.eq_s(override_f) {
            m.offset_distance = bits(override_f);
        }
    });

    // `AIrandf(-1, 1)`: its arguments in `f12`/`f13`.
    c.f[12] = 0xbf80_0000;
    c.f[13] = 0x3f80_0000;
    call_full(c, AI_RAND_RANGE, [0; 8])?;
    let rand_f = FpuF32(c.f[0]);
    let jitter = rdf(c, desc.wrapping_add(DESC_JITTER));
    let dist_now = read_spline_modifier(c, this, |m| FpuF32(m.offset_distance.to_bits()));
    let dist = dist_now + rand_f * jitter;
    let clamp = dist.lt(FpuF32::ZERO) || read_cursor(c, cursor, SplineCursor::length).lt(dist);
    let dist = if clamp { FpuF32::ZERO } else { dist };

    // The default quad, from read-only data, into both vectors.
    let quad = Vec4::from_bits(rdq(c, SPLINE_QUAD_INIT)).to_f32s();
    with_spline_modifier(c, this, |m| {
        m.offset_distance = bits(dist);
        m.dir = quad;
        m.root_transform_dirty = 1;
        m.ddir = quad;
        m.x2 = 0.0;
        m.y2 = 0.0;
    });
    Ok(this_full)
}

// --- MultiParticle_CreateEmitter (0x00358020). ------------------------------------------------

/// `void MultiParticle_CreateEmitter(MultiParticle* self)` (0x358020): allocate the `count`-word
/// index table (filled with `-1`) at `self+0xc`, allocate the `0x190`-byte emitter block through
/// `cMemMan_alloc`, construct it at `self+0x10`, clear the table through the new emitter, and
/// register the emitter. Returns the last call's whole `v0`.
pub fn multi_particle_create_emitter(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let count = sx(c.read_object::<MultiParticle, _>(this, |p| p.capacity));
    let refs_full = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [
            sx((count as u32) << 2),
            MP_REFS_TAG as u64,
            0x2000_0000,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let mut v1 = sx((count as u32).wrapping_sub(1));
    if count != 0 {
        let mut a0 = refs_full;
        loop {
            c.sw(a0 as u32, u64::MAX);
            v1 = sx((v1 as u32).wrapping_sub(1));
            let more = v1 != u64::MAX;
            a0 = sx((a0 as u32).wrapping_add(4));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0035_8070);
            }
        }
    }

    c.object::<MultiParticle>(this).items = refs_full as u32;
    let block_full = call_full(
        c,
        MEM_MAN_ALLOC,
        [
            MP_EMITTER_SIZE as u64,
            MP_EMITTER_TAG as u64,
            0x2000_0000,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let sys_full = call_full(c, EMITTER_CREATE, [block_full, 0, 0, 0, 0, 0, 0, 0])?;
    // The table pointer and capacity, taken once: the clearing loop writes
    // only the pointed table, never these fields. The guest compares this count signed.
    let (count_now, refs) =
        c.read_object::<MultiParticle, _>(this, |p| (p.capacity as i32, p.items));
    c.object::<MultiParticle>(this).desc = sys_full as u32;
    if count_now > 0 {
        let mut a0: u64 = 0;
        loop {
            let off = (a0 as u32) << 2;
            a0 = sx((a0 as u32).wrapping_add(1));
            let addr = sx(off.wrapping_add(refs));
            c.sw(addr as u32, u64::MAX);
            let more = (a0 as i64) < (count_now as i64);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0035_80d0);
            }
        }
    }

    let (a0, a2) = c.read_object::<MultiParticle, _>(this, |p| (p.desc, p.data));
    call_full(
        c,
        EMITTER_SET_TEMPLATE,
        [sx(a0), MP_TEMPLATE_SOURCE as u64, sx(a2), 0, 0, 0, 0, 0],
    )
}

// --- BoostModifier_BaseCtor_2 (0x00358468). ----------------------------------------------------

/// `BoostModifier* BoostModifier_BaseCtor_2(BoostModifier* self, Obj* obj)` (0x358468): install
/// the base vtable at `self+4`, then call `obj`'s virtual slot 2 (`vt+0x10`/`vt+0x14`) with the
/// delta-adjusted receiver, `self` and `4`, and return the whole incoming `self`.
pub fn boost_modifier_base_ctor_2(c: &mut Cpu, this_full: u64, obj_full: u64) -> R<u64> {
    let this = this_full as u32;
    let obj = obj_full as u32;
    c.sw(this.wrapping_add(BOOST_VTABLE), BOOST_BASE_VTABLE as u64);
    let vt = c.lw(obj.wrapping_add(OBJ_VTABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(VSLOT_DELTA)) as u32;
    let target_wide = c.lw(vt.wrapping_add(VSLOT_FN));
    let target = target_wide as u32;
    let recv = sx(obj.wrapping_add(delta));
    call_full(
        c,
        target,
        [recv, this_full, VSLOT2_ARG as u64, target_wide, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- RailMan_DisableRail (0x00358780). ---------------------------------------------------------

/// `void cRailManNode::disableRail(int idx)` (0x00358780): remove every particle node of the rail
/// slot's part from the world's spatial hash. The count word is re-read after every removal, as the
/// old loop does. Not reproduced: the stale `v0` the old body leaves.
pub fn rail_man_disable_rail(c: &mut Cpu, this_full: u64, idx_full: u64) -> R<()> {
    let this = this_full as u32;
    let slot = this
        .wrapping_add((idx_full as u32).wrapping_shl(2))
        .wrapping_add(RAIL_TABLE);
    let id = rd32(c, slot);
    let part = rail_ref_part(c, id)?;
    let count = c.lw(part.wrapping_add(RAIL_PART_COUNT)) as i64;
    let mut node = rd32(c, part.wrapping_add(RAIL_PART_FIRST));
    if count <= 0 {
        return Ok(());
    }
    let mut done: u32 = 0;
    loop {
        let (min, max) = rail_node_box(c, node);
        let hash = call_full(c, WORLD_CELL_GET, [0; 8])? as u32;
        nash::remove(c, hash, List::Others, sx(node), min, max)?;
        done = done.wrapping_add(1);
        let count = c.lw(part.wrapping_add(RAIL_PART_COUNT)) as i64;
        node = rd32(c, node.wrapping_add(RAIL_NODE_NEXT));
        if !((sx(done) as i64) < count) {
            break;
        }
    }
    Ok(())
}

// --- RailMan_SetRailEnabled (0x00358b28). ------------------------------------------------------

/// `void cRailManNode::addRail(tResourceID key, int add)` (0x358b28; `RailMan_SetRailEnabled`):
/// create the rail manager on first use, scan `RailInfo[0..128]` for the whole-64-bit key and the
/// first free slot, store the key in the selected slot and enable or disable that rail. Returns
/// the old body's leftover `v0`: the selected slot address when the state is already right, the
/// sign-extended negated `4` when no slot was found, or the enable/disable callee's whole result.
pub fn rail_man_set_rail_enabled(c: &mut Cpu, key_full: u64, add_full: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let active = c.lw(gp.wrapping_add(GP_ACTIVE_RAIL_MAN));
    if active == 0 {
        let alloc = call_full(
            c,
            MEM_MAN_ALLOC,
            [
                RAIL_MAN_SIZE as u64,
                RAIL_MAN_TAG as u64,
                0x2000_0000,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        call_full(c, RAIL_MAN_CTOR, [alloc, 1, 0, 0, 0, 0, 0, 0])?;
    }
    let manager = c.lw(gp.wrapping_add(GP_ACTIVE_RAIL_MAN)) as u32;
    let mut slot: Option<u32> = None;
    let base = manager.wrapping_add(RAIL_TABLE);
    for i in 0..RAIL_SLOTS {
        let rid = c.lw(base.wrapping_add(i.wrapping_mul(RAIL_SLOT_STRIDE)));
        if slot.is_none() && rid == u64::MAX {
            slot = Some(i);
        }
        if rid == key_full {
            slot = Some(i);
            break;
        }
        if i + 1 < RAIL_SLOTS && event_due(c) {
            deliver_event_here(c, 0x0035_8b90);
        }
    }

    let idx = match slot {
        None => return Ok(sx(u32::MAX.wrapping_mul(RAIL_SLOT_STRIDE))),
        Some(i) => i,
    };
    let idx4 = sx(idx.wrapping_mul(RAIL_SLOT_STRIDE));
    let at = sx((idx4 as u32).wrapping_add(manager));
    let rid = c.lw((at as u32).wrapping_add(RAIL_TABLE));
    if rid == key_full {
        if add_full == 0 {
            return Ok(at);
        }
    } else if add_full != 0 {
        return Ok(at);
    }
    c.sw((at as u32).wrapping_add(RAIL_TABLE), key_full);
    let a0 = sx(manager);
    let a1 = sx(idx);
    if add_full != 0 {
        call_full(c, RAIL_MAN_ENABLE, [a0, a1, 0, 0, 0, 0, 0, 0])
    } else {
        call_full(c, RAIL_MAN_DISABLE, [a0, a1, 0, 0, 0, 0, 0, 0])
    }
}

// --- AnimCombo_ctor (0x00358c80). --------------------------------------------------------------

/// `cAnimComboNode* cAnimComboNode_ctor(AnimCombo* self, int bucket, tInstanceRecord* instance,
/// const tMakeAnimComboData* adata)` (0x358c80): construct the embedded animation object at
/// `self+0x18`, install the combo vtable, convert the descriptor's rate and life times to
/// seconds at 30 Hz (negative values fall back to the raw/current times), compute the animation
/// speed per timer tick, copy the stop flags, allocate the transform array and clear the combos'
/// counters. Returns the whole incoming `self`.
pub fn anim_combo_ctor(
    c: &mut Cpu,
    this_full: u64,
    bucket_full: u64,
    instance_full: u64,
    adata_full: u64,
) -> R<u64> {
    let this = this_full as u32;
    let instance = instance_full as u32;
    let adata = adata_full as u32;
    call_full(
        c,
        ANIM_OBJECT_CTOR,
        [
            sx(this.wrapping_add(AC_ANIM_OBJECT)),
            bucket_full,
            3,
            instance_full,
            adata_full,
            0,
            0,
            0,
        ],
    )?;
    c.sw(this.wrapping_add(AC_VTABLE), ANIM_COMBO_VTABLE as u64);

    let from2 = rdf(c, adata.wrapping_add(AC_DESC_FROM2));
    let from_neg = from2.lt(FpuF32::ZERO);
    let model = c.lw(instance.wrapping_add(AC_INST_MODEL)) as u32;
    let from = if from_neg {
        rdf(c, adata.wrapping_add(AC_DESC_TO_TIME))
    } else {
        from2
    };
    let rate_scale_addr = gp_minus(c, GP_RATE_SCALE);
    let rate_scale = rdf(c, rate_scale_addr);
    let rate = from * rate_scale;
    wrf(c, this.wrapping_add(AC_RATE), rate);

    let to2 = rdf(c, adata.wrapping_add(AC_DESC_TO2));
    let life_neg = to2.lt(FpuF32::ZERO);
    let life = if life_neg {
        rdf(c, model.wrapping_add(MODEL_ANIM_TIME))
    } else {
        let life_scale_addr = gp_minus(c, GP_LIFE_SCALE);
        let life_scale = rdf(c, life_scale_addr);
        to2 * life_scale
    };
    wrf(c, this.wrapping_add(AC_TO2), life);

    let appman_addr = gp_plus(c, GP_APP_MAN);
    let appman = c.lw(appman_addr) as u32;
    let speed2 = rdf(c, adata.wrapping_add(AC_DESC_SPEED2));
    let speed_scale_addr = gp_minus(c, GP_SPEED_SCALE);
    let speed_scale = rdf(c, speed_scale_addr);
    let hz_word = rd32(c, appman.wrapping_add(APP_TIMER_HZ));
    let hz = FpuF32::from_i32(hz_word as i32);
    let meshes = read_anim_node(c, this.wrapping_add(AC_ANIM_NODE), |a| a.num_anim_meshes);
    let size = sx((meshes as u32) << 6);
    let speed = (speed2 * speed_scale).div(hz);
    wrf(c, this.wrapping_add(AC_SPEED), speed);

    let stop_word = c.lw(adata.wrapping_add(AC_DESC_STOP));
    let stop = (0u64 < stop_word) as u64;
    c.sb(this.wrapping_add(AC_STOP), stop);
    let stop_word2 = c.lw(adata.wrapping_add(AC_DESC_STOP));
    let stop_in_place = ((stop_word2 as u32) >> 31) as u64;
    c.sb(this.wrapping_add(AC_STOP_IN_PLACE), stop_in_place);

    let alloc = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [size, ANIM_XFORM_TAG as u64, 0x2000_0000, 0, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(AC_XFORMS), alloc);
    c.sb(this.wrapping_add(AC_ACTIVE2), 0);
    c.sb(this.wrapping_add(AC_COMPLETE2), 0);
    c.sw(this.wrapping_add(AC_FIELD4), 0);
    Ok(this_full)
}

// --- AnimCombo_v15 (0x00358eb8). ---------------------------------------------------------------

fn mark_combo_flags(c: &mut Cpu, s: u32) -> u64 {
    let node = s.wrapping_add(AC_NODE);
    let v = node_flags(c, node) | 1;
    set_node_flags(c, node, v);
    1
}

/// `int AnimCombo_v15(cAnimComboNode* self)` (0x358eb8): one step of a combo's own clock. Sets
/// the frame start/end sentinels; unless complete, steps the embedded object when inactive,
/// counts the delay down when active, or advances the clock (clamped at `ToTime2`, completing
/// on `Stop`) and runs the end-script hook. Returns 1, or 0 when the end-script hook reports the
/// clock finished.
pub fn anim_combo_v15(c: &mut Cpu, this: u32) -> R<u64> {
    let s = this;
    let sentinel_addr = gp_minus(c, GP_COMBO_SENTINEL);
    let sentinel = f32::from_bits(rdf(c, sentinel_addr).0);
    let anim = s.wrapping_add(AC_ANIM_NODE);
    with_anim_node(c, anim, |a| {
        a.frame_end = sentinel;
        a.frame_start = sentinel;
    });
    let complete = c.lb(s.wrapping_add(AC_COMPLETE2)) != 0;
    if complete {
        return Ok(1);
    }

    let active = c.lb(s.wrapping_add(AC_ACTIVE2));
    if active == 0 {
        call_full(
            c,
            ANIM_OBJECT_V15,
            [sx(s.wrapping_add(AC_ANIM_OBJECT)), 0, 0, 0, 0, 0, 0, 0],
        )?;
        return Ok(1);
    }

    let object = s.wrapping_add(AC_ANIM_OBJECT);
    let delay = read_anim_object(c, object, |o| o.delay);
    if delay < 0 {
        return Ok(mark_combo_flags(c, s));
    }
    if delay > 0 {
        with_anim_object(c, object, |o| o.delay = delay.wrapping_sub(1));
        return Ok(mark_combo_flags(c, s));
    }

    let curr2 = rdf(c, s.wrapping_add(AC_CURR2));
    let speed = rdf(c, s.wrapping_add(AC_SPEED));
    let to2 = rdf(c, s.wrapping_add(AC_TO2));
    let pos = curr2 + speed;
    let frame_time = read_anim_node(c, anim, |a| a.curr_time);
    let reached = to2.le(pos);
    with_anim_node(c, anim, |a| {
        a.frame_end = frame_time;
        a.frame_start = frame_time;
    });
    wrf(c, s.wrapping_add(AC_CURR2), pos);
    if reached {
        let stop = c.lb(s.wrapping_add(AC_STOP));
        wrf(c, s.wrapping_add(AC_CURR2), to2);
        if stop != 0 {
            c.sb(s.wrapping_add(AC_COMPLETE2), 1);
        }
        c.sb(s.wrapping_add(AC_ACTIVE2), 0);
    }

    let fired = call_full(c, ANIM_OBJECT_FIRE_END, [sx(anim), 0, 0, 0, 0, 0, 0, 0])?;
    if fired != 0 {
        Ok(mark_combo_flags(c, s))
    } else {
        Ok(0)
    }
}

// --- AnimDelta_ctor_2 (0x00359270). ------------------------------------------------------------

/// `cAnimDeltaNode* cAnimDeltaNode::cAnimDeltaNode(int bucket, cBxReplayFrame* data)`
/// (0x359270): construct the embedded anim object, install the delta vtable at `self+0x3c`, let
/// the stream's slot-2 read load the 4-byte delta at `self+0x6c`, and return the whole incoming
/// `self`.
pub fn anim_delta_ctor_2(
    c: &mut Cpu,
    this_full: u64,
    bucket_full: u64,
    stream_full: u64,
) -> R<u64> {
    let this = this_full as u32;
    call_full(
        c,
        ANIM_OBJECT_CTOR_2,
        [this_full, bucket_full, stream_full, 0, 0, 0, 0, 0],
    )?;
    c.sw(this.wrapping_add(DELTA_VTABLE), ANIM_DELTA_VTABLE as u64);
    let stream = stream_full as u32;
    let vt = c.lw(stream) as u32;
    let delta = c.lh(vt.wrapping_add(VSLOT_DELTA)) as u32;
    let target = c.lw(vt.wrapping_add(VSLOT_FN)) as u32;
    let recv = sx(stream.wrapping_add(delta));
    let out = sx(this.wrapping_add(DELTA_CTOR_READ_OFF));
    call_full(c, target, [recv, out, 4, 0, 0, 0, 0, 0])?;
    Ok(this_full)
}

// --- AnimDelta_v15 (0x003592d0). ---------------------------------------------------------------

fn mark_delta_flags(c: &mut Cpu, s: u32) -> u64 {
    let node = s.wrapping_add(DELTA_OBJ);
    let v = node_flags(c, node) | 1;
    set_node_flags(c, node, v);
    1
}

/// `bool AnimDelta_v15(cAnimDeltaNode* self)` (0x3592d0): one step of the delta animation.
/// Stores the sentinel in `+0x24`/`+0x28`; when inactive returns 1, otherwise either counts the
/// delay down / calls the owner's slot `+0x110` and returns, or updates the delta, steps the
/// embedded anim object and sets `+4` from the remaining time. Returns 1, or 0 on the
/// virtual-call path.
pub fn anim_delta_v15(c: &mut Cpu, this_full: u64) -> R<u64> {
    let s = this_full as u32;
    let sentinel_addr = gp_minus(c, GP_DELTA_SENTINEL);
    let sentinel = f32::from_bits(rdf(c, sentinel_addr).0);
    let anim = s.wrapping_add(DELTA_ANIM_NODE);
    with_anim_node(c, anim, |a| {
        a.frame_end = sentinel;
        a.frame_start = sentinel;
    });
    let complete = read_anim_object(c, s, |o| o.complete);
    if complete != 0 {
        return Ok(1);
    }

    let v = rdf(c, s.wrapping_add(DELTA_VALUE));
    let delay = read_anim_object(c, s, |o| o.delay);
    let v_pos = FpuF32::ZERO.lt(v);
    if !v_pos {
        if delay > 0 {
            with_anim_object(c, s, |o| o.delay = delay.wrapping_sub(1));
        }
        let stop2 = read_anim_object(c, s, |o| o.complete);
        if stop2 != 0 {
            let vt = c.lw(s.wrapping_add(DELTA_VTABLE)) as u32;
            let delta = c.lh(vt.wrapping_add(DELTA_OWNER_SLOT)) as u32;
            let target = c.lw(vt.wrapping_add(DELTA_OWNER_SLOT_FN)) as u32;
            let obj = s.wrapping_add(DELTA_OBJ);
            let recv = sx(obj.wrapping_add(delta));
            call_full(c, target, [recv, 1, 0, 0, 0, 0, 0, 0])?;
            return Ok(0);
        }
        return Ok(mark_delta_flags(c, s));
    }

    if delay < 0 {
        return Ok(mark_delta_flags(c, s));
    }
    if delay == 0 {
        let delta_abs = FpuF32(read_anim_object(c, s, |o| o.speed).to_bits()).abs();
        let newv = v - delta_abs;
        let negative = newv.lt(FpuF32::ZERO);
        wrf(c, s.wrapping_add(DELTA_VALUE), newv);
        if negative {
            wrf(c, s.wrapping_add(DELTA_VALUE), FpuF32::ZERO);
        }
    }

    call_full(c, ANIM_OBJECT_V15, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    let v2 = rdf(c, s.wrapping_add(DELTA_VALUE));
    let still_pos = FpuF32::ZERO.lt(v2);
    with_anim_object(c, s, |o| o.active = still_pos as u32);
    Ok(1)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_spline_modifier_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spline_modifier_ctor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_multi_particle_create_emitter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_particle_create_emitter(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_boost_modifier_base_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = boost_modifier_base_ctor_2(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_rail_man_disable_rail(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rail_man_disable_rail(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_rail_man_set_rail_enabled(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rail_man_set_rail_enabled(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_anim_combo_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_combo_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_anim_combo_v15(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_combo_v15(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_anim_delta_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_delta_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_anim_delta_v15(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_delta_v15(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0035_9460, a_spline_modifier_ctor, "SplineModifier_ctor"),
    (
        0x0035_8020,
        a_multi_particle_create_emitter,
        "MultiParticle_CreateEmitter",
    ),
    (
        0x0035_8468,
        a_boost_modifier_base_ctor_2,
        "BoostModifier_BaseCtor_2",
    ),
    (
        0x0035_8b28,
        a_rail_man_set_rail_enabled,
        "RailMan_SetRailEnabled",
    ),
    (0x0035_8780, a_rail_man_disable_rail, "RailMan_DisableRail"),
    (0x0035_8c80, a_anim_combo_ctor, "AnimCombo_ctor"),
    (0x0035_8eb8, a_anim_combo_v15, "AnimCombo_v15"),
    (0x0035_9270, a_anim_delta_ctor_2, "AnimDelta_ctor_2"),
    (0x0035_92d0, a_anim_delta_v15, "AnimDelta_v15"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_intersect::transform_modifiers::SplineModifier;

    // The words of the typed parts, at their block offsets (tests only).
    const AC_DELAY: u32 = 0x24;
    const AC_FRAME_TIME: u32 = 0x34;
    const AC_FLAGS: u32 = 0x5a;
    const AC_NUM_MESHES: u32 = 0x74;
    const DELTA_STOP: u32 = 0x08;
    const DELTA_DELAY: u32 = 0x0c;
    const DELTA_DELTA: u32 = 0x10;
    const DELTA_FLAGS: u32 = 0x42;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row
    /// `multiparticle_2`).
    const GATE: u32 = DATA + 0x2d10;
    const MAGIC: u32 = 0x5e22_0022;

    /// Private fixture range for this module: DATA + 0x18_0000 .. 0x19_4000.
    const FIX: u32 = DATA + 0x18_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const CFG_SIZE: u32 = 0x200;

    // Fake configuration words (relative to CFG).
    const CFG_PATH_LEN: u32 = 0x00;
    const CFG_PATH_NODE: u32 = 0x04;
    const CFG_RAND_F0: u32 = 0x08;
    const CFG_ALLOC_RET: u32 = 0x10;
    const CFG_MEM_RET: u32 = 0x18;
    const CFG_SYS_RET: u32 = 0x20;
    const CFG_FINAL_RET: u32 = 0x28;
    const CFG_CTOR_T0: u32 = 0x30;
    const CFG_FEND_RET: u32 = 0x38;
    const CFG_MUT_FLAG: u32 = 0x40;
    const CFG_MUT_VAL: u32 = 0x44;
    const CFG_ENABLE_RET: u32 = 0x48;
    const CFG_DISABLE_RET: u32 = 0x50;
    /// The capacity `Emitter_Create` leaves in the particle, when the flag is set.
    const CFG_CAPACITY_SET: u32 = 0x58;
    const CFG_CAPACITY: u32 = 0x5c;

    // `MultiParticle` fields.
    const MP_CAPACITY: u32 = 0x00;
    const MP_TEMPLATE: u32 = 0x08;

    // Fixture objects: DATA + 0x18_1000 .. 0x19_3200.
    const SPL_SELF: u32 = FIX + 0x1000;
    const SPL_DESC: u32 = FIX + 0x1300;
    const MP_SELF: u32 = FIX + 0x2000;
    const MP_REFS: u32 = FIX + 0x2400;
    const MP_BLOCK: u32 = FIX + 0x2500;
    const MP_SYS: u32 = FIX + 0x2700;
    const BOOST_SELF: u32 = FIX + 0x3000;
    const BOOST_OBJ: u32 = FIX + 0x3100;
    const BOOST_VT: u32 = FIX + 0x3200;
    const RAIL_MGR_A: u32 = FIX + 0x4000;
    const RAIL_MGR_B: u32 = FIX + 0x5000;
    const COMBO_SELF: u32 = FIX + 0x6000;
    const COMBO_INST: u32 = FIX + 0x6200;
    const COMBO_MODEL: u32 = FIX + 0x6300;
    const COMBO_ADATA: u32 = FIX + 0x6400;
    const COMBO_TIMER: u32 = FIX + 0x6500;
    const COMBO_V15_SELF: u32 = FIX + 0x7000;
    const DELTA_CTOR_SELF: u32 = FIX + 0x8000;
    const DELTA_STREAM: u32 = FIX + 0x8200;
    const DELTA_VT: u32 = FIX + 0x8300;
    const DELTA_V15_SELF: u32 = FIX + 0x9000;
    const DELTA_V15_VT: u32 = FIX + 0x9200;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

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
        put64(c, RESULT, 0);
        for i in 0..(CFG_SIZE / 4) {
            put32(c, CFG + 4 * i, 0);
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
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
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
        fake_spline_init_path s11 OVERRIDE_003451C0 f_003451c0__generated |c| {
            let out = c.g[A0][0] as u32;
            let path = c.g[A1][0] as u32;
            let node = c.bus.read32(CFG + CFG_PATH_NODE);
            let len = c.bus.read32(CFG + CFG_PATH_LEN);
            // The live cursor on the typed side, the block on the generated one.
            with_cursor(c, out, |k| {
                k.spline_id = path;
                k.seg_index = 0;
                k.seg = node;
                k.length = f32::from_bits(len);
            });
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_ai_rand_range s10 OVERRIDE_00317830 f_00317830__generated |c| {
            c.f[0] = c.bus.read32(CFG + CFG_RAND_F0);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_operator_new_named s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_mem_man_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_MEM_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_emitter_create s12 OVERRIDE_00370018 f_00370018__generated |c| {
            if c.bus.read32(CFG + CFG_CAPACITY_SET) != 0 {
                let capacity = c.bus.read32(CFG + CFG_CAPACITY);
                c.with_view::<MultiParticle, _>(MP_SELF, |p| p.capacity = capacity);
            }
            c.g[V0][0] = c.bus.read64(CFG + CFG_SYS_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_emitter_set_template s12 OVERRIDE_003705E0 f_003705e0__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_FINAL_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_rail_man_ctor s11 OVERRIDE_003584F0 f_003584f0__generated |c| {
            let gp = c.g[GP][0] as u32;
            let this = c.g[A0][0];
            c.bus.write32(gp.wrapping_add(GP_ACTIVE_RAIL_MAN), this as u32);
            c.g[V0][0] = this;
            c.pc = c.g[RA][0] as u32;
        };
        fake_world_get s09 OVERRIDE_002D1BD8 f_002d1bd8__generated |c| {
            c.g[V0][0] = sx(RAIL_HOLDER);
            c.pc = c.g[RA][0] as u32;
        };
        fake_cell_get s09 OVERRIDE_002D1BE0 f_002d1be0__generated |c| {
            c.g[V0][0] = sx(RAIL_CELL);
            c.pc = c.g[RA][0] as u32;
        };
        fake_findkey s10 OVERRIDE_00328F28 f_00328f28__generated |c| {
            // The real `SpatialKey_FromAABB`, folded: the typed side takes the key from its
            // owned-result core (proven against the generated body in the intersect crate).
            fakes::fold(c, ssx3_ee::s10::f_00328f28__generated)
        };
        fake_hash_remove s10 OVERRIDE_003284B8 f_003284b8__generated |c| {
            fakes::sum_lent(c, c.g[A3][0] as u32, 4, KEY_SUMS);
            fakes::change_words(c, CHANGES);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_builtin_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_rail_man_enable s11 OVERRIDE_00358998 f_00358998__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_ENABLE_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_rail_man_disable s11 OVERRIDE_00358780 f_00358780__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_DISABLE_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_anim_object_ctor s11 OVERRIDE_00341AA0 f_00341aa0__generated |c| {
            c.bus.write64(CFG + CFG_CTOR_T0, c.g[T0][0]);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_anim_object_ctor_2 s11 OVERRIDE_00341C80 f_00341c80__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_anim_object_v15 s11 OVERRIDE_00341D48 f_00341d48__generated |c| {
            if c.bus.read32(CFG + CFG_MUT_FLAG) != 0 {
                let this = c.g[A0][0] as u32;
                let v = c.bus.read32(CFG + CFG_MUT_VAL);
                c.bus.write32(this.wrapping_add(DELTA_VALUE), v);
            }
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_anim_object_fire_end s11 OVERRIDE_0034EBA0 f_0034eba0__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_FEND_RET);
            c.pc = c.g[RA][0] as u32;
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

    macro_rules! pair {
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

    fn rail_table_other(c: &mut Cpu, mgr: u32) {
        for i in 0..RAIL_SLOTS {
            put32(
                c,
                mgr.wrapping_add(RAIL_TABLE + 4 * i),
                0x8000_0000u32.wrapping_add(i),
            );
        }
    }

    fn rail_slot(c: &mut Cpu, mgr: u32, i: u32, v: u32) {
        put32(c, mgr.wrapping_add(RAIL_TABLE + 4 * i), v);
    }

    // --- SplineModifier_ctor. -----------------------------------------------------------------
    // Branches: speed >= 0 / < 0 (initial distance 0 vs path length); descriptor override zero
    // (+0 and -0 compare equal) vs non-zero (overwrites distance); descriptor flag zero vs
    // non-zero (including sign-bit set); jitter with rand result negative, past path length,
    // inside path length and equal to it, plus FPU edge cases. Calls InitPath (out self+0xd8,
    // sign-extended path field), SetSpeed (whole self, f12 = speed bits) and AIrandf
    // (f12 = -1, f13 = 1); copies the guest quad twice; returns the whole 64-bit self. The typed
    // side adopts the modifier and its cursor (the InitPath fake and the real SetSpeed write the
    // live parts); the null-self test below covers the view path.

    pair!(
        old_spline_modifier_ctor,
        new_spline_modifier_ctor,
        ssx3_ee::s11::f_00359460__generated,
        a_spline_modifier_ctor
    );

    #[test]
    fn spline_modifier_ctor_boundary() {
        const ENTRY: u32 = 0x0035_9460;
        fakes::boundary(
            old_spline_modifier_ctor,
            new_spline_modifier_ctor,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = SPL_SELF;
                let desc = SPL_DESC;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, desc, 0x40 / 4);
                put32(c, GAME_GP.wrapping_sub(GP_DEG2RAD), 0x3c8e_fa36);
                put32(c, GAME_GP.wrapping_sub(0x2a60), 0x3dcc_cccd);
                for i in 0..4u32 {
                    let w = r.next_u32();
                    put32(c, 0x004f_f120 + 4 * i, w);
                }
                let path = match seed % 6 {
                    0 => 0u32,
                    1 => 0x1234_5678,
                    2 => 0xffff_fff0,
                    _ => r.next_u32() | 1,
                };
                put32(c, desc + DESC_PATH, path);
                put32(c, desc + DESC_A, r.next_u32());
                put32(c, desc + DESC_B, r.next_u32());
                let (speed, override_f, jitter, path_len, rand_f0, flag) = match seed % 8 {
                    0 => (
                        1.0f32.to_bits(),
                        0u32,
                        2.0f32.to_bits(),
                        5.0f32.to_bits(),
                        (-1.0f32).to_bits(),
                        0u32,
                    ),
                    1 => (
                        1.0f32.to_bits(),
                        7.0f32.to_bits(),
                        1.0f32.to_bits(),
                        5.0f32.to_bits(),
                        1.0f32.to_bits(),
                        1u32,
                    ),
                    2 => (
                        1.0f32.to_bits(),
                        2.0f32.to_bits(),
                        1.0f32.to_bits(),
                        5.0f32.to_bits(),
                        0.5f32.to_bits(),
                        0xffff_ffff,
                    ),
                    3 => (
                        (-1.0f32).to_bits(),
                        0u32,
                        1.0f32.to_bits(),
                        5.0f32.to_bits(),
                        0.0f32.to_bits(),
                        0u32,
                    ),
                    4 => (
                        0.0f32.to_bits(),
                        (-0.0f32).to_bits(),
                        3.0f32.to_bits(),
                        5.0f32.to_bits(),
                        0.5f32.to_bits(),
                        0u32,
                    ),
                    5 => (
                        (-0.0f32).to_bits(),
                        1.5f32.to_bits(),
                        2.0f32.to_bits(),
                        5.0f32.to_bits(),
                        (-0.5f32).to_bits(),
                        0u32,
                    ),
                    6 => (
                        (-2.5f32).to_bits(),
                        10.0f32.to_bits(),
                        0.0f32.to_bits(),
                        5.0f32.to_bits(),
                        1.0f32.to_bits(),
                        0u32,
                    ),
                    _ => {
                        let speed = r.edge_f32();
                        let override_f = if seed % 2 == 0 { 0 } else { r.next_u32() };
                        let jitter = r.edge_f32();
                        let path_len = r.edge_f32();
                        let rand_f0 = r.edge_f32();
                        (
                            speed,
                            override_f,
                            jitter,
                            path_len,
                            rand_f0,
                            (seed % 3) as u32,
                        )
                    }
                };
                put32(c, desc + DESC_SPEED, speed);
                put32(c, desc + DESC_ANGLE, r.edge_f32());
                put32(c, desc + DESC_OVERRIDE, override_f);
                put32(c, desc + DESC_JITTER, jitter);
                put32(c, desc + DESC_FLAG, flag);
                put32(c, desc + DESC_SCALE, r.edge_f32());
                put32(c, desc + DESC_END, r.edge_f32());
                put32(c, CFG + CFG_PATH_LEN, path_len);
                put32(c, CFG + CFG_PATH_NODE, r.next_u32());
                put32(c, CFG + CFG_RAND_F0, rand_f0);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | desc as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // An allocation that failed (a null modifier): the words land where the old body put them,
    // through views, and no typed part is made there.
    #[test]
    fn a_null_spline_modifier_is_not_adopted() {
        let mut c = crate::difftest::fresh();
        prepare(&mut c, 0, 0x0035_9460);
        put32(&mut c, SPL_DESC + DESC_SPEED, 1.0f32.to_bits());
        put32(&mut c, SPL_DESC + DESC_FLAG, 1);
        assert_eq!(
            spline_modifier_ctor(&mut c, 0, SPL_DESC as u64).ok(),
            Some(0)
        );
        assert!(c.live_object::<SplineModifier>(0).is_none());
        assert!(c.live_object::<SplineCursor>(SPLINE_CURSOR_AT).is_none());
        assert_eq!(c.bus.read32(0), SPLINE_MODIFIER_VTABLE);
        // `start` (+0x54) and `root_transform_dirty` (+0x58) through the views.
        assert_eq!(c.bus.read32(0x54), 1);
        assert_eq!(c.bus.read32(0x58), 1);
    }

    // --- MultiParticle_CreateEmitter. ---------------------------------------------------------
    // Branches: count 0 (allocation size 0, both fill loops skipped) and counts 1..4 (first
    // fill loop of count words, second clear loop after the emitter is created); whole 64-bit
    // allocation/emitter results with non-zero upper words forwarded and truncated only where
    // the old body stores a 32-bit word; final template call gets sign-extended sys and template
    // words and its whole result is returned. Emitter_Create may leave another capacity: none, a
    // larger one, and two with the high bit set, which the second loop takes for negative.

    pair!(
        old_multi_particle_create_emitter,
        new_multi_particle_create_emitter,
        |c: &mut Cpu| {
            c.release_object(MP_SELF);
            ssx3_ee::s11::f_00358020__generated(c)
        },
        a_multi_particle_create_emitter
    );

    #[test]
    fn multi_particle_create_emitter_boundary() {
        const ENTRY: u32 = 0x0035_8020;
        fakes::boundary(
            old_multi_particle_create_emitter,
            new_multi_particle_create_emitter,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, MP_SELF, 0x20 / 4);
                fill(c, &mut r, MP_REFS, 0x40 / 4);
                fill(c, &mut r, MP_BLOCK, 0x190 / 4);
                fill(c, &mut r, MP_SYS, 0x40 / 4);
                let count = match seed % 8 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 0,
                    6 => 2,
                    _ => r.next_u32() % 5,
                };
                put32(c, MP_SELF + MP_CAPACITY, count);
                put32(c, MP_SELF + MP_TEMPLATE, r.next_u32());
                adopt_stale::<MultiParticle>(c, MP_SELF);
                let after = [count, 0, 6, 0x8000_0000, 0xffff_ffff][(seed / 8 % 5) as usize];
                put32(c, CFG + CFG_CAPACITY_SET, (after != count) as u32);
                put32(c, CFG + CFG_CAPACITY, after);
                put64(
                    c,
                    CFG + CFG_ALLOC_RET,
                    high_bits(&mut r, seed) | MP_REFS as u64,
                );
                put64(
                    c,
                    CFG + CFG_MEM_RET,
                    high_bits(&mut r, seed / 2) | MP_BLOCK as u64,
                );
                put64(
                    c,
                    CFG + CFG_SYS_RET,
                    high_bits(&mut r, seed / 3) | MP_SYS as u64,
                );
                put64(c, CFG + CFG_FINAL_RET, full64(&mut r));
                c.g[A0][0] = high_bits(&mut r, seed) | MP_SELF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BoostModifier_BaseCtor_2. ------------------------------------------------------------
    // Branches: positive, zero, negative and odd i16 receiver deltas (sign-extended and added
    // to the low word of `obj`); the virtual target is a synthetic miss-hook address. The
    // whole 64-bit self and object lanes are preserved and the whole 64-bit self is returned.

    pair!(
        old_boost_modifier_base_ctor_2,
        new_boost_modifier_base_ctor_2,
        ssx3_ee::s11::f_00358468__generated,
        a_boost_modifier_base_ctor_2
    );

    #[test]
    fn boost_modifier_base_ctor_2_boundary() {
        const ENTRY: u32 = 0x0035_8468;
        fakes::boundary(
            old_boost_modifier_base_ctor_2,
            new_boost_modifier_base_ctor_2,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, BOOST_SELF, 0x40 / 4);
                fill(c, &mut r, BOOST_OBJ, 0x40 / 4);
                fill(c, &mut r, BOOST_VT, 0x20 / 4);
                put32(c, BOOST_OBJ, BOOST_VT);
                let delta = match seed % 6 {
                    0 => 0i16,
                    1 => 4,
                    2 => -4,
                    3 => 0x7ffc,
                    4 => i16::MIN,
                    _ => r.next_u32() as i16,
                };
                put16(c, BOOST_VT + 0x10, delta as u16);
                put32(c, BOOST_VT + 0x14, fakes::FAKE + 0x40);
                c.g[A0][0] = high_bits(&mut r, seed) | BOOST_SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | BOOST_OBJ as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- RailMan_SetRailEnabled. --------------------------------------------------------------
    // Branches: missing manager (cMemMan_alloc + ctor, ctor writes the global) vs existing
    // manager; scan key found at slot 0/7/127 vs absent with first free slot 0/1/2 vs no free
    // slot; key matched/not matched and add 0 / 1 / high-bit-only non-zero / all-ones; existing
    // key + add 0 returns early, other/absent key + add nonzero returns early, free/other key
    // + add 0 stores and calls disableRail, matching key + add nonzero stores and calls
    // enableRail; whole 64-bit key and add comparisons (non-canonical upper words). Leaves the
    // old body's leftover v0 on every path.

    pair!(
        old_rail_man_set_rail_enabled,
        new_rail_man_set_rail_enabled,
        ssx3_ee::s11::f_00358b28__generated,
        a_rail_man_set_rail_enabled
    );

    #[test]
    fn rail_man_set_rail_enabled_boundary() {
        const ENTRY: u32 = 0x0035_8b28;
        fakes::boundary(
            old_rail_man_set_rail_enabled,
            new_rail_man_set_rail_enabled,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let mode = seed % 14;
                let create = matches!(mode, 0 | 1 | 11);
                let mgr = if create {
                    put32(c, GAME_GP.wrapping_add(GP_ACTIVE_RAIL_MAN), 0);
                    RAIL_MGR_B
                } else {
                    put32(c, GAME_GP.wrapping_add(GP_ACTIVE_RAIL_MAN), RAIL_MGR_A);
                    RAIL_MGR_A
                };
                fill(c, &mut r, mgr, 0x220 / 4);
                rail_table_other(c, mgr);
                let add = match (seed / 14) % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x1_0000_0000,
                    _ => u64::MAX,
                };
                let mut key = match mode {
                    0 => 2u64,
                    1 => 3,
                    2 => 4,
                    3 => 9,
                    4 => 9,
                    5 => 6,
                    6 => u64::MAX,
                    7 => 0xdead_beef_0000_0005,
                    8 => 7,
                    9 => 8,
                    10 => 5,
                    11 => 9,
                    12 => 0xffff_ffff_ffff_fffd,
                    _ => (r.next_u32() % 8) as u64,
                };
                let mut add = add;
                match mode {
                    0 => rail_slot(c, mgr, 0, u32::MAX),
                    1 => rail_slot(c, mgr, 5, 3),
                    2 => rail_slot(c, mgr, 7, 4),
                    3 => rail_slot(c, mgr, 2, u32::MAX),
                    5 => {
                        rail_slot(c, mgr, 0, u32::MAX);
                        rail_slot(c, mgr, 10, 6);
                    }
                    6 => rail_slot(c, mgr, 0, u32::MAX),
                    7 => {
                        rail_slot(c, mgr, 0, 5);
                        rail_slot(c, mgr, 1, u32::MAX);
                    }
                    8 => rail_slot(c, mgr, 127, 7),
                    9 => {
                        rail_slot(c, mgr, 0, 8);
                        rail_slot(c, mgr, 5, u32::MAX);
                    }
                    10 => {
                        for i in 0..RAIL_SLOTS {
                            rail_slot(c, mgr, i, u32::MAX);
                        }
                    }
                    _ => {
                        if mode == 13 {
                            for i in 0..RAIL_SLOTS {
                                let pick = r.next_u32() % 3;
                                let v = match pick {
                                    0 => u32::MAX,
                                    1 => r.next_u32() % 8,
                                    _ => 0x8000_0000u32.wrapping_add(i),
                                };
                                rail_slot(c, mgr, i, v);
                            }
                            if seed % 3 == 0 {
                                key = high_bits(&mut r, seed) | 1;
                            }
                            if seed % 5 == 0 {
                                add = 0;
                            } else {
                                add = full64(&mut r) | 1;
                            }
                        }
                    }
                }
                if create {
                    put64(c, CFG + CFG_MEM_RET, high_bits(&mut r, seed) | mgr as u64);
                }
                put64(c, CFG + CFG_ENABLE_RET, full64(&mut r));
                put64(c, CFG + CFG_DISABLE_RET, full64(&mut r));
                c.g[A0][0] = key;
                c.g[A1][0] = add;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- AnimCombo_ctor. ----------------------------------------------------------------------
    // Branches: FromTime2 negative vs non-negative (and zero / -0), ToTime2 negative vs
    // non-negative (life from model+0x14 vs scaled), Stop zero/positive/negative/high-bit
    // (Stop = != 0, StopInPlace = sign bit), NumAnimMeshes 0..4/negative/random (size word),
    // TimerHz positive/zero/negative/random. Whole 64-bit self/instance/adata lanes are
    // forwarded (T0 recorded by the ctor fake), the whole self is returned.

    pair!(
        old_anim_combo_ctor,
        new_anim_combo_ctor,
        ssx3_ee::s11::f_00358c80__generated,
        a_anim_combo_ctor
    );

    #[test]
    fn anim_combo_ctor_boundary() {
        const ENTRY: u32 = 0x0035_8c80;
        fakes::boundary(old_anim_combo_ctor, new_anim_combo_ctor, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, COMBO_SELF, 0x100 / 4);
            fill(c, &mut r, COMBO_INST, 0x100 / 4);
            fill(c, &mut r, COMBO_MODEL, 0x40 / 4);
            fill(c, &mut r, COMBO_ADATA, 0x60 / 4);
            fill(c, &mut r, COMBO_TIMER, 0x40 / 4);
            put32(c, COMBO_INST + AC_INST_MODEL, COMBO_MODEL);
            let inv30 = (1.0f32 / 30.0).to_bits();
            put32(c, GAME_GP.wrapping_sub(GP_RATE_SCALE), inv30);
            put32(c, GAME_GP.wrapping_sub(GP_LIFE_SCALE), inv30);
            put32(c, GAME_GP.wrapping_sub(GP_SPEED_SCALE), 0.5f32.to_bits());
            put32(c, GAME_GP.wrapping_add(GP_APP_MAN), COMBO_TIMER);
            let hz = match seed % 7 {
                0 => 30u32,
                1 => 60,
                2 => 1,
                3 => 0,
                4 => (-30i32) as u32,
                5 => 0x7fff_ffff,
                _ => r.next_u32(),
            };
            put32(c, COMBO_TIMER + 0x10, hz);
            let from2 = match seed % 5 {
                0 => 0.0f32.to_bits(),
                1 => (-0.0f32).to_bits(),
                2 => (-1.5f32).to_bits(),
                3 => r.edge_f32(),
                _ => r.f32(5.0),
            };
            put32(c, COMBO_ADATA + 0x28, from2);
            put32(c, COMBO_ADATA + 0x10, r.edge_f32());
            let to2 = match seed % 5 {
                0 => 0.0f32.to_bits(),
                1 => (-0.0f32).to_bits(),
                2 => (-0.75f32).to_bits(),
                3 => r.edge_f32(),
                _ => r.f32(5.0),
            };
            put32(c, COMBO_ADATA + 0x2c, to2);
            put32(c, COMBO_ADATA + 0x30, r.edge_f32());
            let stop = match seed % 6 {
                0 => 0u32,
                1 => 1,
                2 => u32::MAX,
                3 => 2,
                4 => 0x8000_0000,
                _ => r.next_u32(),
            };
            put32(c, COMBO_ADATA + 0x34, stop);
            let meshes = match seed % 7 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 4,
                5 => u32::MAX,
                _ => r.next_u32() & 7,
            };
            put32(c, COMBO_SELF + AC_NUM_MESHES, meshes);
            put64(
                c,
                CFG + CFG_ALLOC_RET,
                high_bits(&mut r, seed) | (FIX + 0x6800) as u64,
            );
            c.g[A0][0] = high_bits(&mut r, seed) | COMBO_SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = high_bits(&mut r, seed / 2) | COMBO_INST as u64;
            c.g[A3][0] = high_bits(&mut r, seed / 3) | COMBO_ADATA as u64;
        });
    }

    // --- AnimCombo_v15. -----------------------------------------------------------------------
    // Branches: AnimComplete2 clear and set (+1/0x80 early return); AnimActive2 zero (step
    // object and return 1); delay negative / zero / positive; clock advance with reached true
    // and false, Stop clear/set, frame start/end/CurrTime2 writes, complete/active bytes, and
    // the end-script hook returning zero or nonzero (including high-word-only nonzero) with the
    // flags halfword update. Whole 64-bit hook arguments are the sign-extended object offsets.

    pair!(
        old_anim_combo_v15,
        new_anim_combo_v15,
        ssx3_ee::s11::f_00358eb8__generated,
        a_anim_combo_v15
    );

    #[test]
    fn anim_combo_v15_boundary() {
        const ENTRY: u32 = 0x0035_8eb8;
        fakes::boundary(old_anim_combo_v15, new_anim_combo_v15, 144, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let s = COMBO_V15_SELF;
            fill(c, &mut r, s, 0x100 / 4);
            put32(
                c,
                GAME_GP.wrapping_sub(GP_COMBO_SENTINEL),
                match seed % 5 {
                    0 => 0,
                    1 => 0x5015_02f9,
                    2 => 0x7fc0_0000,
                    3 => u32::MAX,
                    _ => r.edge_f32(),
                },
            );
            let fend = match (seed / 12) % 6 {
                0 => 0u64,
                1 => 0x1_0000_0000,
                2 => u64::MAX,
                3 => 1,
                4 => 0xdead_beef_0000_0000,
                _ => full64(&mut r),
            };
            put64(c, CFG + CFG_FEND_RET, fend);
            let mode = seed % 12;
            let complete = match mode {
                0 => 1u8,
                1 => 0x80,
                _ => 0,
            };
            let active = match mode {
                2 | 3 | 11 => 0u8,
                _ => 1u8,
            };
            put32(c, CFG + CFG_MUT_FLAG, 0);
            put32(c, CFG + CFG_MUT_VAL, 0);
            c.bus.write8(s + AC_COMPLETE2, complete);
            c.bus.write8(s + AC_ACTIVE2, active);
            c.bus.write8(s + AC_STOP, 0);
            let (stop, curr2, speed, to2, frame_time) = match mode {
                6 => (
                    0u8,
                    1.0f32.to_bits(),
                    2.0f32.to_bits(),
                    3.0f32.to_bits(),
                    0x3f80_0000u32,
                ),
                7 => (
                    1u8,
                    0.5f32.to_bits(),
                    1.0f32.to_bits(),
                    1.5f32.to_bits(),
                    0x4000_0000u32,
                ),
                10 => (
                    0x80u8,
                    1.0f32.to_bits(),
                    0.25f32.to_bits(),
                    2.0f32.to_bits(),
                    0x4040_0000u32,
                ),
                _ => (
                    if seed % 2 == 0 { 0 } else { 1 },
                    r.edge_f32(),
                    r.edge_f32(),
                    r.edge_f32(),
                    r.edge_f32(),
                ),
            };
            c.bus.write8(s + AC_STOP, stop);
            put32(c, s + AC_CURR2, curr2);
            put32(c, s + AC_SPEED, speed);
            put32(c, s + AC_TO2, to2);
            put32(c, s + AC_FRAME_TIME, frame_time);
            let delay = match mode {
                4 => (-1i32) as u32,
                5 => 0x8000_0000u32,
                6 | 7 | 10 => 0u32,
                8 => 3,
                9 => 0x7fff_ffff,
                _ => r.next_u32(),
            };
            put32(c, s + AC_DELAY, delay);
            let flags = match seed % 4 {
                0 => 0u16,
                1 => 2,
                2 => 0xffff,
                _ => r.next_u32() as u16,
            };
            put16(c, s + AC_FLAGS, flags);
            c.g[A0][0] = high_bits(&mut r, seed) | s as u64;
        });
    }

    // --- AnimDelta_ctor_2. --------------------------------------------------------------------
    // Branches: positive, zero, negative, large and odd i16 vtable deltas (sign-extended and
    // added to the stream's low word); whole 64-bit self/bucket/stream lanes forwarded to the
    // base constructor, sign-extended self+0x6c out pointer and 4-byte size to the stream read;
    // returns the whole incoming self.

    pair!(
        old_anim_delta_ctor_2,
        new_anim_delta_ctor_2,
        ssx3_ee::s11::f_00359270__generated,
        a_anim_delta_ctor_2
    );

    #[test]
    fn anim_delta_ctor_2_boundary() {
        const ENTRY: u32 = 0x0035_9270;
        fakes::boundary(
            old_anim_delta_ctor_2,
            new_anim_delta_ctor_2,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, DELTA_CTOR_SELF, 0x100 / 4);
                fill(c, &mut r, DELTA_STREAM, 0x40 / 4);
                fill(c, &mut r, DELTA_VT, 0x20 / 4);
                put32(c, DELTA_STREAM, DELTA_VT);
                let delta = match seed % 6 {
                    0 => 0i16,
                    1 => 4,
                    2 => -4,
                    3 => 0x7ffc,
                    4 => i16::MIN,
                    _ => r.next_u32() as i16,
                };
                put16(c, DELTA_VT + 0x10, delta as u16);
                put32(c, DELTA_VT + 0x14, fakes::FAKE + 0x20);
                c.g[A0][0] = high_bits(&mut r, seed) | DELTA_CTOR_SELF as u64;
                c.g[A1][0] = if seed % 5 == 0 { 0 } else { full64(&mut r) };
                c.g[A2][0] = high_bits(&mut r, seed / 2) | DELTA_STREAM as u64;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- AnimDelta_v15. -----------------------------------------------------------------------
    // Branches: stop word (+0x8) nonzero (early return 1); stop clear with v <= 0 and delay
    // positive/zero/negative (decrement store or skipped, flags mark); stop clear with v > 0 and
    // delay negative (flags mark, no call) or non-negative; delay zero delta subtraction with a
    // positive result, exact zero and negative clamp to zero; +0.0/-0.0/denormal and PS2 edge
    // comparisons; AnimObject_v15 mutating +0x6c after the call (positive/zero result sets +4
    // 1/0); whole 64-bit self forwarded to the call. Not reachable from the entry guard (and so
    // not reached by any fixture): the inner `self+0x8 != 0` virtual-slot-0x110 branch in the
    // v <= 0 path.

    pair!(
        old_anim_delta_v15,
        new_anim_delta_v15,
        ssx3_ee::s11::f_003592d0__generated,
        a_anim_delta_v15
    );

    #[test]
    fn anim_delta_v15_boundary() {
        const ENTRY: u32 = 0x0035_92d0;
        fakes::boundary(old_anim_delta_v15, new_anim_delta_v15, 128, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let s = DELTA_V15_SELF;
            fill(c, &mut r, s, 0x100 / 4);
            fill(c, &mut r, DELTA_V15_VT, 0x120 / 4);
            put32(
                c,
                GAME_GP.wrapping_sub(GP_DELTA_SENTINEL),
                match seed % 5 {
                    0 => 0,
                    1 => 0x5015_02f9,
                    2 => 0x7fc0_0000,
                    3 => u32::MAX,
                    _ => r.edge_f32(),
                },
            );
            let vdelta = (r.next_u32() as i16 & !3) as u16;
            put16(c, DELTA_V15_VT + 0x110, vdelta);
            put32(c, DELTA_V15_VT + 0x114, fakes::FAKE + 0x80);
            put32(c, s + DELTA_VTABLE, DELTA_V15_VT);
            let mode = seed % 16;
            let mut stop_word = 0u32;
            let mut v_bits = 0x3f80_0000u32;
            let mut delay = 1u32;
            let mut delta_bits = 0x3f00_0000u32;
            let mut mut_flag = 0u32;
            let mut mut_val = 0u32;
            match mode {
                0 => stop_word = 1,
                1 => stop_word = 0x8000_0000,
                2 => {
                    v_bits = (-1.0f32).to_bits();
                    delay = 5;
                }
                3 => {
                    v_bits = 0;
                    delay = 0;
                }
                4 => {
                    v_bits = 0;
                    delay = (-3i32) as u32;
                }
                5 => {
                    v_bits = 1.0f32.to_bits();
                    delay = (-1i32) as u32;
                }
                6 => {
                    v_bits = 2.0f32.to_bits();
                    delay = 3;
                }
                7 => {
                    v_bits = 2.0f32.to_bits();
                    delay = 3;
                    mut_flag = 1;
                    mut_val = (-1.0f32).to_bits();
                }
                8 => {
                    v_bits = 1.0f32.to_bits();
                    delay = 0;
                    delta_bits = 0.5f32.to_bits();
                }
                9 => {
                    v_bits = 1.0f32.to_bits();
                    delay = 0;
                    delta_bits = 2.0f32.to_bits();
                }
                10 => {
                    v_bits = 0.25f32.to_bits();
                    delay = 0;
                    delta_bits = 0.25f32.to_bits();
                }
                11 => {
                    v_bits = 1.0f32.to_bits();
                    delay = 0;
                    delta_bits = (-0.5f32).to_bits();
                    mut_flag = 1;
                    mut_val = 2.0f32.to_bits();
                }
                12 => {
                    v_bits = (-0.0f32).to_bits();
                    delay = 1;
                }
                13 => {
                    v_bits = 1;
                    delay = 0;
                }
                14 => {
                    v_bits = 1.0f32.to_bits();
                    delay = 0;
                    delta_bits = 0;
                    mut_flag = 1;
                    mut_val = 0;
                }
                _ => {
                    stop_word = 0;
                    v_bits = r.edge_f32();
                    delay = r.next_u32();
                    delta_bits = r.edge_f32();
                    if seed % 2 == 0 {
                        mut_flag = 1;
                        mut_val = r.edge_f32();
                    }
                }
            }
            put32(c, s + DELTA_STOP, stop_word);
            put32(c, s + DELTA_DELAY, delay);
            put32(c, s + DELTA_DELTA, delta_bits);
            put32(c, s + DELTA_VALUE, v_bits);
            put32(c, CFG + CFG_MUT_FLAG, mut_flag);
            put32(c, CFG + CFG_MUT_VAL, mut_val);
            let flags = match seed % 4 {
                0 => 0u16,
                1 => 2,
                2 => 0xffff,
                _ => r.next_u32() as u16,
            };
            put16(c, s + DELTA_FLAGS, flags);
            c.g[A0][0] = high_bits(&mut r, seed) | s as u64;
        });
    }

    // --- RailMan_DisableRail. ------------------------------------------------------------------
    // The rail fixture: a rail manager whose slot `idx` holds a reference id, resolved through the
    // world's tables (`func_002D1BD8`'s fake answers the holder) to a particle part with a chain
    // of one to four nodes (a box each, centre signs from the seed: all eight octants, some boxes
    // straddle a cell border so the key grows), and the spatial cell (`func_002D1BE0`'s fake) with
    // eight roots whose tables are empty (freed after the removal) or hold one live word. The old
    // body's `SpatialKey_FromAABB` runs real code, folded; `SpatialHash_Remove` and the delete
    // are recording fakes.
    // Branches: count 0 / negative / 1..4; the reference's table absent or its entry absent (a
    // null part: count read at address 0x20, zero); idx 0..3 with whole-register junk in the high
    // lanes; empty and non-empty root tables. Not reached: a key no cell holds (the old body
    // would not end either).

    const RAIL_THIS: u32 = FIX + 0x1_5000;
    const RAIL_HOLDER: u32 = FIX + 0x1_5400;
    const RAIL_MGR: u32 = FIX + 0x1_5500;
    const RAIL_TABLES: u32 = FIX + 0x1_5600;
    const RAIL_REFTAB: u32 = FIX + 0x1_5700;
    const RAIL_ENTRIES: u32 = FIX + 0x1_5800;
    const RAIL_PART: u32 = FIX + 0x1_5900;
    const RAIL_NODES: u32 = FIX + 0x1_5a00;
    const RAIL_CELL: u32 = FIX + 0x1_7000;
    const RAIL_OCTS: u32 = FIX + 0x1_8000;
    /// The keys lent to the hash calls, summed up.
    const KEY_SUMS: u32 = FIX + 0x1_8f00;
    /// The words the hash calls change, see [`fakes::change_words`].
    const CHANGES: u32 = FIX + 0x1_8f40;
    const GP_KEY_SCALE: u32 = 0x2df8;
    const GP_KEY_MARGIN: u32 = 0x2df4;

    fn rail_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let factor = [0.714_285_7f32, 1.0, 0.5, 2.0][(seed % 4) as usize];
        let margin = [0.2f32, 0.05, 0.5][((seed / 4) % 3) as usize];
        let span = [10.0f32, 3000.0, 40000.0][((seed / 12) % 3) as usize];
        put32(c, GAME_GP - GP_KEY_SCALE, factor.to_bits());
        put32(c, GAME_GP - GP_KEY_MARGIN, margin.to_bits());
        put32(c, RAIL_HOLDER, RAIL_MGR);
        put32(c, RAIL_MGR + 8, RAIL_TABLES);
        // Reference id: table selector 0 or 1 (the low byte), entry index 1..3.
        let sel = seed % 2;
        let index = 1 + seed % 3;
        let idx = (seed / 2) % 4;
        put32(
            c,
            RAIL_TABLES + 4 * sel,
            if seed % 11 == 0 { 0 } else { RAIL_REFTAB },
        );
        put32(c, RAIL_REFTAB + 0x44, RAIL_ENTRIES);
        let entry = if seed % 7 == 6 {
            0
        } else {
            ((RAIL_PART >> 2) << 8) | (r.next_u32() & 0xff)
        };
        put32(c, RAIL_ENTRIES + 4 * index, entry);
        put32(c, RAIL_THIS + RAIL_TABLE + 4 * idx, (index << 8) | sel);
        let count: u32 = match seed % 13 {
            0 => 0xffff_fffe,
            1 => 0,
            k => 1 + k % 4,
        };
        put32(c, RAIL_PART + RAIL_PART_COUNT, count);
        put32(c, RAIL_PART + RAIL_PART_FIRST, RAIL_NODES);
        for k in 0..4u32 {
            let node = RAIL_NODES + 0x100 * k;
            fill(c, r, node, 0x88 / 4);
            let next = if k < 3 {
                RAIL_NODES + 0x100 * (k + 1)
            } else {
                RAIL_NODES
            };
            put32(c, node + RAIL_NODE_NEXT, next);
            for ax in 0..3u32 {
                let sign = if (seed >> (ax + k)) & 1 == 0 {
                    1.0f32
                } else {
                    -1.0
                };
                let centre = sign * (span * 0.25 + f32::from_bits(r.f32(span * 0.25)).abs());
                let half = 0.5 + f32::from_bits(r.f32(span * 0.1)).abs();
                put32(c, node + 0x6c + 4 * ax, (centre - half).to_bits());
                put32(c, node + 0x78 + 4 * ax, (centre + half).to_bits());
            }
        }
        // The hash calls change the count, the first node's next, or both.
        let count = (RAIL_PART + RAIL_PART_COUNT, 1 + (seed / 3) % 4);
        let next = (RAIL_NODES + RAIL_NODE_NEXT, RAIL_NODES + 0x200);
        let changes = [
            (seed / 13 % 2 == 1).then_some(count),
            (seed / 26 % 2 == 1).then_some(next),
        ];
        fakes::set_changes(c, CHANGES, changes.into_iter().flatten());
        // The null part reads address 0x20 / 0x24.
        put32(c, 0x20, 0);
        put32(c, 0x24, 0);
        // The spatial cell: the counter and eight roots (tables empty or with one live word).
        put32(c, RAIL_CELL + 0xa0, r.next_u32());
        for root in 0..8u32 {
            let at = RAIL_CELL
                + if root & 1 != 0 { 0x50 } else { 0 }
                + if root & 2 != 0 { 0x28 } else { 0 }
                + if root & 4 != 0 { 0x14 } else { 0 };
            let table = RAIL_OCTS + 0x100 * root;
            put32(c, at + 0x10, table);
            for w in 0..12u32 {
                put32(c, table + 4 * w, 0);
            }
            if (seed + root) % 3 == 0 {
                put32(c, table + 4 * ((seed + root) % 11), 0x1234_5678);
            }
        }
        c.g[A0][0] = high_bits(r, seed) | RAIL_THIS as u64;
        c.g[A1][0] = high_bits(r, seed / 3) | idx as u64;
    }

    pair_void!(
        old_disable_rail,
        new_disable_rail,
        ssx3_ee::s11::f_00358780__generated,
        a_rail_man_disable_rail
    );

    #[test]
    fn rail_man_disable_rail_boundary() {
        fakes::boundary(old_disable_rail, new_disable_rail, 156, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_8780);
            rail_fixture(c, &mut r, seed);
        });
    }
}
