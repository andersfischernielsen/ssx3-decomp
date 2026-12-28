//! `worldsphtree` (the world's cell tree and the boost nodes), native
//! (`docs/plans/single-loop.md`, cluster n10, list `list-n10-intersect-worldsphtree-23`): the
//! subtree walks that collide the cells (`Cell_CollideVolumeSubtree`,
//! `Cell_CollideObjectsSubtree`), the static constructor thunk (`Collision_GlobalCtors`) and the boost
//! node (`cBoostNode` constructor and `applyBoost`, `BoostModifier_v07`).
//!
//! The cells (eight child pointers and three list heads), the list items (the `next` link), the
//! query, the callback context, the boost
//! node and its definition, the objects and their v-tables stay in guest RAM where the
//! register-level callers and callees read them, through the named offsets below. Everything
//! else is typed values: the walks are loops over the list and the children, the boost vectors
//! are four-lane values (`VuF32`, the VU0 arithmetic of the old bodies in the same order), the
//! scratch buffers the old bodies kept in their frames are one `framed` buffer of the old size
//! (only the vector `applyBoost` is handed lives there, at the old offset).
//!
//! The callees belong to other units and are called by address with the registers they take:
//! `Cell_CollideInstance`/`Cell_CollideObject`/`Cell_CollideObjectEx` (`a0` the query or
//! context whole, `a1` the item), the two recursions of this file (`a0` the child, `a1` the
//! query or context whole), `Collision_StaticInit`
//! (`a0`, `a1`), `WorldObj_ctor` (`a0..a3` and `t0` as they came in, `t1..t3` left as the caller
//! had them: the old body never touches them), the object's `getVelocity` and `applyBoost`
//! through its v-table (`a0` the object plus the halfword adjustment; `applyBoost` also `a1` the
//! vector) and `World_GetSecondsPerTick` (`f0`). Doublewords the old bodies hand on unchanged
//! (the query, the context, `this`) go on
//! whole; the pointers loaded from RAM are sign-extended words. A callee's stale `a2`/`a3` (the
//! old bodies leave their own values there) are not reproduced: the typed side passes zero for
//! registers the callee does not take. Every call, the recursion included, goes by address so it
//! is the same call the register-level bodies make.
//!
//! The order of reads and stores is the old body's: a list item's `next` link is read after the
//! callback returned, each child pointer after the call on the child before.
//!
//! Not reproduced on purpose: cycle charges, event delivery at the loop back edges, the saved
//! registers and frames of the old bodies, the VU0 registers (`vf3..vf8`, ACC, Q) and the FPU
//! condition bit and scratch registers they leave behind, the `v0` of the `void` functions
//! (the constructor returns `this` whole), and the stale `a1..a3`/`t1..t3` of callees that take
//! fewer registers. `f12`/`f13` are not touched. No kernel service is used.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::read_cell;

type R<T> = Result<T, Unwound>;

/// A four-lane vector (`x`, `y`, `z`, `w`) in VU0 arithmetic.
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `Cell_CollideInstance(query, instance)`.
const COLLIDE_INSTANCE: u32 = 0x0033_5960;
/// `Cell_CollideObject(query, object)`.
const COLLIDE_OBJECT: u32 = 0x0033_5b90;
/// `Cell_CollideObjectEx(context, object)`.
const COLLIDE_OBJECT_EX: u32 = 0x0033_6d40;
/// `Cell_CollideVolumeSubtree(cell, query)`.
const COLLIDE_VOLUME_SUBTREE: u32 = 0x0034_0fa0;
/// `Cell_CollideObjectsSubtree(cell, context)`.
const COLLIDE_OBJECTS_SUBTREE: u32 = 0x0034_10c0;
/// `Collision_StaticInit(1, 0xffff)`.
const COLLISION_STATIC_INIT: u32 = 0x0034_00d8;
/// `WorldObj_ctor(this, bucket, type, instance; definition)`.
const WORLD_OBJ_CTOR: u32 = 0x0034_fb00;
/// `World_GetSecondsPerTick()` (`f0`).
const GET_UPDATE_TIME: u32 = 0x002d_1c70;

// --- Cell and list items. ------------------------------------------------------------------------

/// The eight child pointers (words).
#[cfg(test)]
const CELL_CHILDREN: u32 = 0x00;
/// The head of the object list.
#[cfg(test)]
const CELL_OBJECTS: u32 = 0x20;
/// The head of the instance list.
#[cfg(test)]
const CELL_INSTANCES: u32 = 0x24;
/// The lists among a cell's `lists`.
const LIST_OBJECTS: usize = 0;
const LIST_INSTANCES: usize = 1;
/// An item of any list: the next item.
const ITEM_NEXT: u32 = 0x00;

// --- The boost node. --------------------------------------------------------------------------------

/// `cBoostNode`: the v-table pointer, the instance, the boost vector (a quad), the maximum speed,
/// the drag, `BoostTime` (the total, in ticks), the time left and the type.
const NODE_VTABLE: u32 = 0x0c;
const NODE_INSTANCE: u32 = 0x18;
const NODE_BOOST: u32 = 0x20;
const NODE_MAX_SPEED: u32 = 0x30;
const NODE_DRAG: u32 = 0x34;
const NODE_BOOST_TIME: u32 = 0x38;
const NODE_TIME_LEFT: u32 = 0x3c;
const NODE_TYPE: u32 = 0x40;
/// `cBoostNode_vtbl`.
const NODE_VTBL: u32 = 0x0049_14e0;
/// The instance's matrix (four quads).
const INSTANCE_MATRIX: u32 = 0x10;
/// The boost's definition: the type (a halfword), `BoostTime` (seconds), the drag, the maximum
/// speed and the direction (three floats).
const DEF_TYPE: u32 = 0x04;
const DEF_BOOST_TIME: u32 = 0x08;
const DEF_DRAG: u32 = 0x0c;
const DEF_MAX_SPEED: u32 = 0x10;
const DEF_DIRECTION: u32 = 0x14;
/// A type-2 boost points along the up vector when the definition gives no direction, the others
/// along the zero vector.
const T4VECT_ZERO: u32 = 0x004f_f120;
const T4VECT_Y_AXIS: u32 = 0x004f_f150;
/// `gp + 0x2a74`: the application manager, with the timer ticks per second at `+ 0x10`;
/// `gp - 0x2b98`: the scale of the definition's maximum speed.
const GP_APP_MAN: u32 = 0x2a74;
const APP_MAN_TIMER_HZ: u32 = 0x10;
const GP_SPEED_SCALE: u32 = 0x2b98;

/// `BoostModifier`: the direction (a quad), the speed limit and the gain.
const MOD_DIRECTION: u32 = 0x10;
const MOD_LIMIT: u32 = 0x20;
const MOD_GAIN: u32 = 0x24;

/// The object's v-table: the velocity getter and the boost receiver (a halfword `this`
/// adjustment, then the method pointer one word further).
const VT_GET_VELOCITY: u32 = 0x10;
const VT_APPLY_BOOST: u32 = 0x20;

/// The frames of the old bodies: `applyBoost`'s vector lives at `+ 0x20` of its frame, the
/// modifier's at `+ 0`.
const APPLY_FRAME: u32 = 0x90;
const APPLY_VECTOR: u32 = 0x20;
const MODIFIER_FRAME: u32 = 0x70;

// --- Helpers. ---------------------------------------------------------------------------------

fn at(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// A `.lit4` float at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
}

/// A quadword load (`lq`/`lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// A quadword store (`sq`/`sqc2`).
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// The VU0 multiply of all four lanes by the broadcast `k`.
fn scale(v: V4, k: VuF32) -> V4 {
    std::array::from_fn(|l| v[l] * k)
}

/// The four-lane dot product the old bodies build in `vf4.x`: the lane products, then `adda.x`
/// (lane x plus lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn dot4(a: V4, b: V4) -> VuF32 {
    let p: V4 = std::array::from_fn(|l| a[l] * b[l]);
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `v / |v|` (all four lanes): `Q = 1 / sqrt(dot)` through RSQRT, then the lanes times `Q`.
fn normalised(v: V4) -> V4 {
    scale(v, VuF32::rsqrt(VuF32::ONE, dot4(v, v)))
}

/// The matrix `rows` times the vector `v`: `mula` of row 0 by `v.x`, `madda` of rows 1 and 2 by
/// `v.y` and `v.z`, `madd` of row 3 by `v.w`, per lane.
fn mat_mul(rows: [V4; 4], v: V4) -> V4 {
    std::array::from_fn(|l| {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        VuF32::madd(acc, rows[3][l], v[3])
    })
}

/// Call the guest function at `f` with the argument registers as given (doublewords the old body
/// hands on unchanged, or sign-extended words it loaded).
fn call_regs(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<()> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the old body's frame: the vector a
/// register-level callee reads); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// The method at `slot` of the v-table of `obj`, called with `this = obj + adjustment` (the
/// halfword in front of the method pointer), `a1` and nothing else; its whole `v0`.
fn vcall(c: &mut Cpu, obj: u32, slot: u32, a1: u64) -> R<u64> {
    let vtable = rd32(c, obj);
    let adjust = c.lh(at(vtable, slot)) as u32;
    let method = rd32(c, at(vtable, slot + 4));
    call_regs(c, method, [sx(at(obj, adjust)), a1, 0, 0])?;
    Ok(c.g[V0][0])
}

/// Each non-empty child of `cell` to `callee` with `a1` whole; each child pointer is read after
/// the call on the child before.
fn each_child(c: &mut Cpu, cell: u32, callee: u32, a1: u64) -> R<()> {
    for k in 0..8usize {
        let child = read_cell(c, cell, |n| n.children[k]);
        if child != 0 {
            call_regs(c, callee, [sx(child), a1, 0, 0])?;
        }
    }
    Ok(())
}

// --- The subtree walks. ---------------------------------------------------------------------------

/// `Cell_CollideVolumeSubtree(cell, query)`: the cell's instances, then its objects, each to its
/// callback with the query whole, then the subtree walk of each child. The next item is read after
/// the callback returned.
fn cell_collide_volume_subtree(c: &mut Cpu, cell: u32, query: u64) -> R<()> {
    for (head, callee) in [
        (LIST_INSTANCES, COLLIDE_INSTANCE),
        (LIST_OBJECTS, COLLIDE_OBJECT),
    ] {
        let mut item = read_cell(c, cell, |n| n.lists[head]);
        while item != 0 {
            call_regs(c, callee, [query, sx(item), 0, 0])?;
            item = rd32(c, at(item, ITEM_NEXT));
        }
    }
    each_child(c, cell, COLLIDE_VOLUME_SUBTREE, query)
}

/// `Cell_CollideObjectsSubtree(cell, context)`: the cell's objects to the object callback with
/// the context whole, then each child. There is no instance list.
fn cell_collide_objects_subtree(c: &mut Cpu, cell: u32, ctx: u64) -> R<()> {
    let mut item = read_cell(c, cell, |n| n.lists[LIST_OBJECTS]);
    while item != 0 {
        call_regs(c, COLLIDE_OBJECT_EX, [ctx, sx(item), 0, 0])?;
        item = rd32(c, at(item, ITEM_NEXT));
    }
    each_child(c, cell, COLLIDE_OBJECTS_SUBTREE, ctx)
}

/// `Collision_GlobalCtors()`: `Collision_StaticInit(1, 0xffff)` (its `v0` is left as it is).
fn collision_global_ctors(c: &mut Cpu) -> R<()> {
    call_regs(c, COLLISION_STATIC_INIT, [1, 0xffff, 0, 0])
}

// --- The boost node. -------------------------------------------------------------------------------

/// `cBoostNode::cBoostNode(this, bucket, type, instance, definition)`: the base constructor
/// first, then the v-table, the type, `BoostTime` in ticks (`seconds * ticks per second`
/// truncated), the boost direction (the definition's, normalised through RSQRT; the up vector
/// for a type 2 or the zero vector when the definition has none), the maximum speed (scaled)
/// and the drag, the time left (the total unless the type is 0) and, for a type 2, the boost
/// flipped through the instance matrix with the maximum speed negated. Returns `this` whole.
fn boost_node_ctor(
    c: &mut Cpu,
    this: u64,
    bucket: u64,
    node_type: u64,
    instance: u64,
    def: u64,
) -> R<u64> {
    // `t0` (the definition) and `t1..t3` go on as they came in.
    call_regs(c, WORLD_OBJ_CTOR, [this, bucket, node_type, instance])?;
    let (me, d) = (this as u32, def as u32);
    let gp = c.g[GP][0] as u32;
    let app = rd32(c, at(gp, GP_APP_MAN));
    wr32(c, at(me, NODE_VTABLE), NODE_VTBL);
    let ty = c.lh(at(d, DEF_TYPE)) as u32;
    wr32(c, at(me, NODE_TYPE), ty);
    let hz = FpuF32::from_i32(rd32(c, at(app, APP_MAN_TIMER_HZ)) as i32);
    let ticks = rdf(c, at(d, DEF_BOOST_TIME)) * hz;
    wr32(c, at(me, NODE_BOOST_TIME), ticks.to_i32() as u32);

    let zero = FpuF32::ZERO;
    let dir = |c: &mut Cpu, k: u32| rdf(c, at(d, DEF_DIRECTION + 4 * k));
    let none = dir(c, 0).eq_s(zero) && dir(c, 1).eq_s(zero) && dir(c, 2).eq_s(zero);
    let boost = if none {
        rdq(c, if ty == 2 { T4VECT_Y_AXIS } else { T4VECT_ZERO })
    } else {
        let v = [dir(c, 0), dir(c, 1), dir(c, 2)].map(|f| VuF32(f.0));
        normalised([v[0], v[1], v[2], VuF32::ZERO])
    };
    wrq(c, at(me, NODE_BOOST), boost);

    let max_speed = rdf(c, at(d, DEF_MAX_SPEED)) * lit(c, GP_SPEED_SCALE);
    let ty = rd32(c, at(me, NODE_TYPE));
    wrf(c, at(me, NODE_MAX_SPEED), max_speed);
    let drag = rdf(c, at(d, DEF_DRAG));
    wrf(c, at(me, NODE_DRAG), drag);
    let time = if ty != 0 {
        rd32(c, at(me, NODE_BOOST_TIME))
    } else {
        0
    };
    wr32(c, at(me, NODE_TIME_LEFT), time);

    if ty == 2 {
        let inst = rd32(c, at(me, NODE_INSTANCE));
        let flipped = scale(rdq(c, at(me, NODE_BOOST)), VuF32(0xbf80_0000));
        let m = at(inst, INSTANCE_MATRIX);
        let rows = [0, 0x10, 0x20, 0x30].map(|k| rdq(c, at(m, k)));
        let limit = rdf(c, at(me, NODE_MAX_SPEED));
        wrq(c, at(me, NODE_BOOST), mat_mul(rows, flipped));
        wrf(c, at(me, NODE_MAX_SPEED), -limit);
    }
    Ok(this)
}

/// `cBoostNode::applyBoost(this, obj)`: the object's velocity (through its v-table) against the
/// boost direction (the velocity's own when the boost has none): a type 2 pushes `direction *
/// max speed * drag` while the velocity along the direction is not negative, the others
/// `direction * (max speed - along) * drag` while that room is positive; the push, times the
/// seconds per tick, goes to the object's `applyBoost` through its v-table.
fn boost_node_apply_boost(c: &mut Cpu, this: u32, obj: u64) -> R<()> {
    let obj = obj as u32;
    framed(c, APPLY_FRAME, |c, buf| {
        let velocity = vcall(c, obj, VT_GET_VELOCITY, 0)? as u32;
        let boost = rdq(c, at(this, NODE_BOOST));
        let vel = c.peek_at(&[velocity], |c| rdq(c, velocity));
        let zero = FpuF32::ZERO;
        let boost = if boost[..3].iter().all(|l| FpuF32(l.0).eq_s(zero)) {
            normalised(vel)
        } else {
            boost
        };
        let along = FpuF32(dot4(vel, boost).0);
        let max_speed = rdf(c, at(this, NODE_MAX_SPEED));
        let room = max_speed - along;
        let strength = if rd32(c, at(this, NODE_TYPE)) == 2 {
            if !zero.le(along) {
                return Ok(());
            }
            max_speed
        } else {
            if !zero.lt(room) {
                return Ok(());
            }
            room
        };
        let drag = rdf(c, at(this, NODE_DRAG));
        let push = scale(scale(boost, VuF32(strength.0)), VuF32(drag.0));
        call_regs(c, GET_UPDATE_TIME, [0; 4])?;
        let push = scale(push, VuF32(c.f[0]));
        let at_buf = at(buf, APPLY_VECTOR);
        wrq(c, at_buf, push);
        vcall(c, obj, VT_APPLY_BOOST, sx(at_buf))?;
        Ok(())
    })
}

/// `BoostModifier_v07(this, obj)`: the object's velocity along the modifier's direction against
/// its limit; while there is room (`limit - along > 0`) the direction times the room times the
/// gain times the seconds per tick goes to the object's `applyBoost`.
fn boost_modifier_v07(c: &mut Cpu, this: u32, obj: u64) -> R<()> {
    let obj = obj as u32;
    framed(c, MODIFIER_FRAME, |c, buf| {
        let velocity = vcall(c, obj, VT_GET_VELOCITY, 0)? as u32;
        let limit = rdf(c, at(this, MOD_LIMIT));
        let vel = c.peek_at(&[velocity], |c| rdq(c, velocity));
        let dir = rdq(c, at(this, MOD_DIRECTION));
        let room = limit - FpuF32(dot4(vel, dir).0);
        if !FpuF32::ZERO.lt(room) {
            return Ok(());
        }
        let gain = rdf(c, at(this, MOD_GAIN));
        let push = scale(scale(dir, VuF32(room.0)), VuF32(gain.0));
        call_regs(c, GET_UPDATE_TIME, [0; 4])?;
        let push = scale(push, VuF32(c.f[0]));
        wrq(c, buf, push);
        vcall(c, obj, VT_APPLY_BOOST, sx(buf))?;
        Ok(())
    })
}

// --- Adapters. --------------------------------------------------------------------------------

/// Finish a function that made calls: the whole 64-bit result and the caller's return address
/// back (nothing if a callee unwound).
fn done64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Finish a `void` function that made calls: the caller's return address back (nothing if a
/// callee unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_cell_collide_volume_subtree(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cell_collide_volume_subtree(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_cell_collide_objects_subtree(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cell_collide_objects_subtree(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_collision_global_ctors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = collision_global_ctors(c);
    done_void(c, ra, r);
}

fn a_boost_node_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = boost_node_ctor(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done64(c, ra, r);
}

fn a_boost_node_apply_boost(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = boost_node_apply_boost(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_boost_modifier_v07(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = boost_modifier_v07(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_0fa0,
        a_cell_collide_volume_subtree,
        "Cell_CollideVolumeSubtree",
    ),
    (
        0x0034_10c0,
        a_cell_collide_objects_subtree,
        "Cell_CollideObjectsSubtree",
    ),
    (
        0x0034_1368,
        a_collision_global_ctors,
        "Collision_GlobalCtors",
    ),
    (0x0034_1388, a_boost_node_ctor, "cBoostNode_cBoostNode1"),
    (
        0x0034_1818,
        a_boost_node_apply_boost,
        "cBoostNode_applyBoost",
    ),
    (0x0034_2a88, a_boost_modifier_v07, "BoostModifier_v07"),
];

// --- Tests. ----------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill, put_vec};
    use std::cell::Cell;

    const SEEDS: u32 = 400;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic (also the
    /// machine salt).
    const GATE: u32 = DATA + 0x81f0;
    const MAGIC: u32 = 0x5e0a_001f;
    const STACK: u32 = crate::difftest::SP;
    /// The head of the cell's third list, which none of the walks here reads.
    const CELL_TYPED: u32 = 0x28;

    // The fakes' state: the call counter, the call index at which a fake unwinds (`u32::MAX`:
    // none), the word the result wrappers store `v0` in, the scripted pokes (six `(call index,
    // address, value)` triples: when the fake of that call returns it stores the word, as a callee
    // that changes the tree, a list or the object would) and the journal (one slot
    // per call: a tag, the registers the callee takes whole at `+0x08`, the `applyBoost` quad at
    // `+0x50`).
    const COUNTER: u32 = DATA + 0x10000;
    const UNWIND_AT: u32 = DATA + 0x10004;
    const RESULT: u32 = DATA + 0x10008;
    const POKES: u32 = DATA + 0x10040;
    const POKE_COUNT: u32 = 6;
    const LOG: u32 = DATA + 0x12000;
    const LOG_SLOT: u32 = 0x60;
    const LOG_SLOTS: u32 = 64;

    // The tree: the cell under test, its eight children (identities: the recursion is faked), the
    // pool of list items (the lists share it, and their `next` links only point forward).
    const ROOT: u32 = DATA + 0x14000;
    const CHILD: u32 = DATA + 0x14100;
    const NODES: u32 = DATA + 0x15000;
    const NODE_SIZE: u32 = 0x180;
    const NODE_COUNT: u32 = 32;
    // The query (or the callback context).
    const QUERY: u32 = DATA + 0x18400;
    // The boost: the node or modifier, its definition, the instances, the application managers,
    // the object with the two v-tables it switches between, the velocity quads and the pointers
    // `getVelocity` answers, the world.
    const THIS: u32 = DATA + 0x1c000;
    const DEF: u32 = DATA + 0x1c100;
    const INST: u32 = DATA + 0x1c200;
    const INST2: u32 = DATA + 0x1c300;
    const APPMAN: u32 = DATA + 0x1c400;
    const APPMAN2: u32 = DATA + 0x1c440;
    const OBJ: u32 = DATA + 0x1c500;
    const VT: u32 = DATA + 0x1c600;
    const VT2: u32 = DATA + 0x1c700;
    const QUADS: u32 = DATA + 0x1c800;
    const SCRIPT: u32 = DATA + 0x1c900;
    const WORLD: u32 = DATA + 0x1ca00;
    /// The world pointer's distance below `gp`.
    const GP_WORLD: u32 = 0x848;
    /// The real v-table methods of the object (`cBeing::getVelocity`, `cBeing::applyBoost`).
    const GET_VELOCITY_FN: u32 = 0x0014_0910;
    const APPLY_BOOST_FN: u32 = 0x0012_50a8;
    /// The `this` adjustments the fixtures' v-table entries take, as halfwords.
    const ADJUSTMENTS: [u32; 7] = [0, 4, 0x10, 0xfff8, 0x7ffc, 0x8000, 0xf940];
    /// Ticks per second: the usual, the extremes and the ones a conversion does not survive.
    const HZ: [u32; 8] = [60, 30, 120, 0, 1, 0xffff_ffff, 0x7fff_ffff, 0x8000_0000];

    // The bits of `SEEN` (what the fakes and the fixtures saw): 0..7 the recursion called with
    // child k.
    const B_INSTANCE: u32 = 8;
    const B_OBJECT: u32 = 9;
    const B_OBJECT_EX: u32 = 10;
    const B_STATIC: u32 = 12;
    /// `applyBoost` reached / `getVelocity` answered and nothing applied, plus 1 for a type 2
    /// boost node.
    const B_APPLIED: u32 = 20;
    const B_SKIPPED: u32 = 22;
    const B_ZERO_DIR: u32 = 24;
    /// The constructor's classes (0..8, see `classify_ctor`).
    const B_CTOR: u32 = 32;

    thread_local! {
        static SEEN: Cell<u64> = const { Cell::new(0) };
        /// `getVelocity` answered and `applyBoost` has not been called yet: the class of the call.
        static PENDING: Cell<Option<u32>> = const { Cell::new(None) };
        /// 1: the fixture is a boost node, 2: a boost modifier, else none.
        static MODE: Cell<u32> = const { Cell::new(0) };
    }

    fn see(bit: u32) {
        SEEN.with(|s| s.set(s.get() | 1u64 << bit));
    }

    fn covered(want: &[u32]) {
        let seen = SEEN.with(|s| s.get());
        let missing: Vec<u32> = want
            .iter()
            .copied()
            .filter(|&b| seen & (1u64 << b) == 0)
            .collect();
        assert!(
            missing.is_empty(),
            "branches never reached (bits): {missing:?}"
        );
    }

    /// A `getVelocity` that was answered and not followed by an `applyBoost` is a skipped boost.
    fn settle() {
        if let Some(k) = PENDING.with(|p| p.take()) {
            see(B_SKIPPED + k);
        }
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn word64(r: &mut Rng) -> u64 {
        let hi = r.next_u32() as u64;
        hi << 32 | r.next_u32() as u64
    }

    /// The register for the word `v`: its sign extension, or (`wide`) a doubleword with the same
    /// low word and a non-zero high word.
    fn reg(r: &mut Rng, v: u32, wide: bool) -> u64 {
        let hi = ((r.next_u32() & 0x7fff_fffe) | 1) as u64;
        if wide { hi << 32 | v as u64 } else { sx(v) }
    }

    /// The argument registers `a0..a3`, `t0..t3` as given, whole.
    fn set_args(c: &mut Cpu, a: &[u64]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = *v;
        }
    }

    /// Floats with the edges: zeros, units, signs, one-ulp neighbours, a denormal, the largest
    /// finite, large; now and then anything.
    fn float(r: &mut Rng) -> u32 {
        if r.next_u32() % 8 == 0 {
            return r.edge_f32();
        }
        pick(
            r,
            &[
                0x0000_0000,
                0x8000_0000,
                0x3f80_0000,
                0xbf80_0000,
                0x3f00_0000,
                0xbf00_0000,
                0x4000_0000,
                0xc000_0000,
                0x4040_0000,
                0x3f80_0001,
                0x3f7f_ffff,
                0x0000_0001,
                0x7f7f_ffff,
                0x4479_0000,
                0x3dcc_cccd,
            ],
        )
    }

    /// A journal register: the callees see the stack buffers of the two bodies at other
    /// addresses (they lay their frames out alike, but the harness's windows differ): a low word
    /// in the stack window is logged as 1 (the upper half is kept).
    fn win(v: u64) -> u64 {
        if (STACK - 0x1000..STACK).contains(&(v as u32)) {
            (v & !0xffff_ffff) | 1
        } else {
            v
        }
    }

    // --- The fake callees (gated by `GATE`: the real bodies run when it is off). ---------------

    /// Count the call; `None` when this call is the scripted unwind (`pc` is set to an address
    /// that is no return address).
    fn enter(c: &mut Cpu) -> Option<u32> {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n.wrapping_add(1));
        if n == c.bus.read32(UNWIND_AT) {
            PENDING.with(|p| p.set(None));
            c.pc = 0xdead_0000 | n << 4;
            return None;
        }
        Some(n)
    }

    /// Apply the pokes scripted for call `n`, then return to the caller.
    fn leave(c: &mut Cpu, n: u32) {
        for k in 0..POKE_COUNT {
            let p = POKES + 12 * k;
            if c.bus.read32(p) == n {
                let (a, v) = (c.bus.read32(p + 4), c.bus.read32(p + 8));
                put32(c, a, v);
            }
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// The journal slot of call `n`: the tag and the registers the callee takes, whole.
    fn log(c: &mut Cpu, n: u32, tag: u64, regs: &[usize]) -> u32 {
        let slot = LOG + LOG_SLOT * (n % LOG_SLOTS);
        put64(c, slot, tag);
        for (i, rg) in regs.iter().enumerate() {
            let v = win(c.g[*rg][0]);
            put64(c, slot + 8 + 8 * i as u32, v);
        }
        slot
    }

    const ALL8: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];

    /// A callee that takes `regs`: journal them, return.
    fn leaf(c: &mut Cpu, tag: u64, regs: &[usize]) {
        let Some(n) = enter(c) else {
            return;
        };
        log(c, n, tag, regs);
        leave(c, n)
    }

    /// One of the two subtree walks called on a child: the child cell (`a0`) and what it is
    /// given (`a1`), whole.
    fn recurse(c: &mut Cpu, tag: u64) {
        let Some(n) = enter(c) else {
            return;
        };
        let child = c.g[A0][0] as u32;
        if let Some(k) = child
            .checked_sub(CHILD)
            .map(|d| d / 0x40)
            .filter(|&k| k < 8)
        {
            see(k);
        }
        log(c, n, tag, &[A0, A1]);
        leave(c, n)
    }

    /// The constructor's cases, after the callee's pokes: the direction (all three components
    /// zero with a type 2 or another type, or which components are non-zero), the type 0 or not,
    /// the type 2.
    fn classify_ctor(c: &mut Cpu) {
        let ty = c.bus.read32(DEF + DEF_TYPE) as u16 as i16 as i32;
        let zero: Vec<bool> = (0..3)
            .map(|k| FpuF32(c.bus.read32(DEF + DEF_DIRECTION + 4 * k)).eq_s(FpuF32::ZERO))
            .collect();
        let none = zero.iter().all(|&z| z);
        see(B_CTOR + if !none { 2 } else { (ty != 2) as u32 });
        for (k, &z) in zero.iter().enumerate() {
            if !none && !z {
                see(B_CTOR + 3 + k as u32);
            }
        }
        see(B_CTOR + if ty == 0 { 6 } else { 7 });
        if ty == 2 {
            see(B_CTOR + 8);
        }
    }

    fn world_obj_ctor(c: &mut Cpu) {
        let Some(n) = enter(c) else {
            return;
        };
        log(c, n, 0x30, &ALL8);
        leave(c, n);
        classify_ctor(c);
    }

    /// `getVelocity` answered: the pointer scripted for this call (a whole `v0`); what the
    /// boost under test will do is decided by the state after the pokes.
    fn get_velocity(c: &mut Cpu) {
        let Some(n) = enter(c) else {
            return;
        };
        log(c, n, 0x10, &[A0]);
        c.g[V0][0] = c.bus.read64(SCRIPT + 8 * (n % 16));
        leave(c, n);
        let mut class = 0;
        if MODE.with(|m| m.get()) == 1 {
            class = (c.bus.read32(THIS + NODE_TYPE) == 2) as u32;
            let none =
                (0..3).all(|k| FpuF32(c.bus.read32(THIS + NODE_BOOST + 4 * k)).eq_s(FpuF32::ZERO));
            if none {
                see(B_ZERO_DIR);
            }
        }
        PENDING.with(|p| p.set(Some(class)));
    }

    /// `applyBoost` on the object: the vector it was given is part of the journal.
    fn apply_boost(c: &mut Cpu) {
        let Some(n) = enter(c) else {
            return;
        };
        let slot = log(c, n, 0x20, &[A0, A1]);
        let quad = c.bus.read128(c.g[A1][0] as u32);
        put64(c, slot + 0x50, quad as u64);
        put64(c, slot + 0x58, (quad >> 64) as u64);
        if let Some(k) = PENDING.with(|p| p.take()) {
            see(B_APPLIED + k);
        }
        leave(c, n)
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $body:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let f: fn(&mut Cpu) = $body;
                    f(c)
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_instance s11 OVERRIDE_00335960 f_00335960__generated |c| {
            see(B_INSTANCE);
            leaf(c, 1, &[A0, A1])
        };
        fake_object s11 OVERRIDE_00335B90 f_00335b90__generated |c| {
            see(B_OBJECT);
            leaf(c, 2, &[A0, A1])
        };
        fake_object_ex s11 OVERRIDE_00336D40 f_00336d40__generated |c| {
            see(B_OBJECT_EX);
            leaf(c, 3, &[A0, A1])
        };
        fake_volume s11 OVERRIDE_00340FA0 f_00340fa0__generated |c| recurse(c, 4);
        fake_objects s11 OVERRIDE_003410C0 f_003410c0__generated |c| recurse(c, 5);
        fake_static_init s11 OVERRIDE_003400D8 f_003400d8__generated |c| {
            see(B_STATIC);
            leaf(c, 9, &[A0, A1])
        };
        fake_world_obj_ctor s11 OVERRIDE_0034FB00 f_0034fb00__generated |c| world_obj_ctor(c);
        fake_get_velocity s01 OVERRIDE_00140910 f_00140910__generated |c| get_velocity(c);
        fake_apply_boost s00 OVERRIDE_001250A8 f_001250a8__generated |c| apply_boost(c);
    }

    // --- The machine. -------------------------------------------------------------------------

    /// A scrambled machine at the old body's entry (the twins need `pc`), the fakes armed, no
    /// pokes, then `fix`; `calls` bounds the call index of the scripted unwind (one seed in five).
    fn run(
        entry: u32,
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        seeds: u32,
        calls: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        SEEN.with(|s| s.set(0));
        PENDING.with(|p| p.set(None));
        MODE.with(|m| m.set(0));
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                settle();
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                put32(c, COUNTER, 0);
                let unwind = if seed % 5 == 0 {
                    r.next_u32() % calls
                } else {
                    u32::MAX
                };
                put32(c, UNWIND_AT, unwind);
                for k in 0..POKE_COUNT {
                    put32(c, POKES + 12 * k, u32::MAX);
                }
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
        settle();
    }

    /// Six scripted pokes: the call after which each is applied (one draw in four: none, else
    /// one of the first `calls`) and the word it stores (`make`).
    fn put_pokes(c: &mut Cpu, r: &mut Rng, calls: u32, make: &dyn Fn(&mut Rng) -> (u32, u32)) {
        for k in 0..POKE_COUNT {
            let n = if r.next_u32() % 4 == 0 {
                u32::MAX
            } else {
                r.next_u32() % calls
            };
            let (addr, v) = make(r);
            let p = POKES + 12 * k;
            put32(c, p, n);
            put32(c, p + 4, addr);
            put32(c, p + 8, v);
        }
    }

    // --- The tree fixtures. -------------------------------------------------------------------

    fn node_at(i: u32) -> u32 {
        NODES + NODE_SIZE * i
    }

    fn child_at(k: u32) -> u32 {
        CHILD + 0x40 * k
    }

    /// The item `j`, or none past the pool (items only link forward: no cycles).
    fn link(j: u32) -> u32 {
        if j >= NODE_COUNT { 0 } else { node_at(j) }
    }

    /// The `next` link of item `i`: none, or one of the three items after it.
    fn chain(r: &mut Rng, i: u32) -> u32 {
        if r.next_u32() % 3 == 0 {
            0
        } else {
            let step = 1 + r.next_u32() % 3;
            link(i + step)
        }
    }

    /// A list head: none, or an item.
    fn list_head(r: &mut Rng) -> u32 {
        if r.next_u32() % 4 == 0 {
            0
        } else {
            node_at(r.next_u32() % NODE_COUNT)
        }
    }

    /// The cell: eight child slots (each empty on one draw in four), the object, instance and typed
    /// lists, over a pool of 32 random items whose chains follow random forward links.
    fn tree(c: &mut Cpu, r: &mut Rng) {
        for i in 0..NODE_COUNT {
            fill(c, r, node_at(i), 0x60);
            let next = chain(r, i);
            put32(c, node_at(i) + ITEM_NEXT, next);
        }
        for k in 0..8 {
            fill(c, r, child_at(k), 0x10);
        }
        fill(c, r, ROOT, 0x10);
        for k in 0..8 {
            let v = if r.next_u32() % 4 == 0 {
                0
            } else {
                child_at(k)
            };
            put32(c, ROOT + CELL_CHILDREN + 4 * k, v);
        }
        for head in [CELL_OBJECTS, CELL_INSTANCES, CELL_TYPED] {
            let h = list_head(r);
            put32(c, ROOT + head, h);
        }
    }

    /// A poke a callee of a walk could make: a list item's link (forward only), a child slot of
    /// the cell, a list head of the cell.
    fn tree_poke(r: &mut Rng) -> (u32, u32) {
        match r.next_u32() % 3 {
            0 => {
                let i = r.next_u32() % NODE_COUNT;
                (node_at(i) + ITEM_NEXT, chain(r, i))
            }
            1 => {
                let slot = r.next_u32() % 8;
                let v = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    child_at(r.next_u32() % 8)
                };
                (ROOT + CELL_CHILDREN + 4 * slot, v)
            }
            _ => {
                let head = [CELL_OBJECTS, CELL_INSTANCES, CELL_TYPED][(r.next_u32() % 3) as usize];
                (ROOT + head, list_head(r))
            }
        }
    }

    /// The fixture of the collide walks: the cell and the query (or context), on random halves of
    /// doublewords with a non-zero high word.
    fn walk(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        tree(c, r);
        put_pokes(c, r, 12, &tree_poke);
        let w = r.next_u32();
        let (cell, query) = (reg(r, ROOT, w & 1 != 0), reg(r, QUERY, w & 2 != 0));
        set_args(c, &[cell, query]);
    }

    // --- The boost fixtures. ------------------------------------------------------------------

    fn adjust_word(r: &mut Rng) -> u32 {
        let adjust = pick(r, &ADJUSTMENTS);
        adjust | r.next_u32() << 16
    }

    /// A v-table: the velocity getter and the boost receiver, each a halfword `this` adjustment
    /// (and random padding above it) and the real method.
    fn put_vtable(c: &mut Cpu, r: &mut Rng, vt: u32) {
        fill(c, r, vt, 0x10);
        for (slot, target) in [
            (VT_GET_VELOCITY, GET_VELOCITY_FN),
            (VT_APPLY_BOOST, APPLY_BOOST_FN),
        ] {
            let adjust = adjust_word(r);
            put32(c, vt + slot, adjust);
            put32(c, vt + slot + 4, target);
        }
    }

    /// The object and what its `getVelocity` can answer: the pointer to a velocity quad (one
    /// answer in four with a non-zero high word, now and then the node's own vector), the quads,
    /// and the world `World_GetSecondsPerTick` reads.
    fn put_object(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, OBJ, 8);
        put32(c, OBJ, VT);
        put_vtable(c, r, VT);
        put_vtable(c, r, VT2);
        for k in 0..16 {
            for lane in 0..4 {
                let v = float(r);
                put32(c, QUADS + 0x10 * k + 4 * lane, v);
            }
        }
        for k in 0..16 {
            let target = match r.next_u32() % 8 {
                0 => THIS + 0x20,
                1 => THIS + 0x10,
                _ => QUADS + 0x10 * (r.next_u32() % 16),
            };
            let v = if r.next_u32() % 4 == 0 {
                (r.next_u32() as u64) << 32 | target as u64
            } else {
                target as u64
            };
            put64(c, SCRIPT + 8 * k, v);
        }
        put32(c, GAME_GP - GP_WORLD, WORLD);
        fill(c, r, WORLD, 0x10);
        let tick = float(r);
        put32(c, WORLD + 0x14, tick);
    }

    /// The pokes of a boost: the object's v-table, the receiver's adjustment, a word of the
    /// boost (`words`), a velocity lane (read after the getter returned), the tick.
    fn boost_pokes(c: &mut Cpu, r: &mut Rng, words: &[u32]) {
        put_pokes(c, r, 1, &|r| match r.next_u32() % 6 {
            0 => (OBJ, VT2),
            1 => (VT + VT_APPLY_BOOST, adjust_word(r)),
            2 | 3 => {
                let word = words[r.next_u32() as usize % words.len()];
                (THIS + word, float(r))
            }
            4 => (WORLD + 0x14, float(r)),
            _ => (
                QUADS + 0x10 * (r.next_u32() % 16) + 4 * (r.next_u32() % 4),
                float(r),
            ),
        });
    }

    fn type_word(r: &mut Rng) -> u32 {
        pick(r, &[0, 1, 2, 2, 3, 0xffff_ffff, 2, 0x0001_0002])
    }

    /// The boost node under test: the vector (all three components zero one time in three), the
    /// maximum speed, the drag, the type.
    fn node_fixture(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        MODE.with(|m| m.set(1));
        fill(c, r, THIS, 0x20);
        for lane in 0..4 {
            let v = float(r);
            put32(c, THIS + NODE_BOOST + 4 * lane, v);
        }
        if r.next_u32() % 3 == 0 {
            for lane in 0..3 {
                let z = pick(r, &[0, 0x8000_0000]);
                put32(c, THIS + NODE_BOOST + 4 * lane, z);
            }
        }
        let (speed, drag, ty) = (float(r), float(r), type_word(r));
        put32(c, THIS + NODE_MAX_SPEED, speed);
        put32(c, THIS + NODE_DRAG, drag);
        put32(c, THIS + NODE_TYPE, ty);
        put_object(c, r);
        boost_pokes(
            c,
            r,
            &[
                NODE_MAX_SPEED,
                NODE_DRAG,
                NODE_BOOST,
                NODE_BOOST + 4,
                NODE_BOOST + 8,
            ],
        );
        let w = r.next_u32();
        let (this, obj) = (reg(r, THIS, w & 1 != 0), reg(r, OBJ, w & 2 != 0));
        set_args(c, &[this, obj]);
    }

    /// The boost modifier under test: the direction, the limit, the gain.
    fn modifier_fixture(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        MODE.with(|m| m.set(2));
        fill(c, r, THIS, 0x20);
        for lane in 0..4 {
            let v = float(r);
            put32(c, THIS + MOD_DIRECTION + 4 * lane, v);
        }
        let (limit, gain) = (float(r), float(r));
        put32(c, THIS + MOD_LIMIT, limit);
        put32(c, THIS + MOD_GAIN, gain);
        put_object(c, r);
        boost_pokes(
            c,
            r,
            &[
                MOD_LIMIT,
                MOD_GAIN,
                MOD_DIRECTION,
                MOD_DIRECTION + 4,
                MOD_DIRECTION + 8,
            ],
        );
        let w = r.next_u32();
        let (this, obj) = (reg(r, THIS, w & 1 != 0), reg(r, OBJ, w & 2 != 0));
        set_args(c, &[this, obj]);
    }

    fn nonzero(r: &mut Rng) -> u32 {
        pick(
            r,
            &[
                0x3f80_0000,
                0xbf80_0000,
                0x4000_0000,
                0x3e99_999a,
                0x42c8_0000,
                0xc2c8_0000,
            ],
        )
    }

    /// A direction of the definition: all three components zero (`0` and `-0`), one component, all
    /// of them, a denormal, tiny values (the squared length underflows), huge ones (it overflows).
    fn put_direction(c: &mut Cpu, r: &mut Rng) {
        let mut d = [0u32; 3];
        match r.next_u32() % 8 {
            0 => {
                for z in d.iter_mut() {
                    *z = pick(r, &[0, 0x8000_0000]);
                }
            }
            1 => d[0] = nonzero(r),
            2 => d[1] = nonzero(r),
            3 => d[2] = nonzero(r),
            4 => {
                for z in d.iter_mut() {
                    *z = nonzero(r);
                }
            }
            5 => d[0] = pick(r, &[1, 0x8000_0001, 0x007f_ffff]),
            6 => d = [0x1e3c_e508; 3],
            _ => d = [0x60ad_78ec; 3],
        }
        for (k, v) in d.into_iter().enumerate() {
            put32(c, DEF + DEF_DIRECTION + 4 * k as u32, v);
        }
    }

    fn def_type_word(r: &mut Rng) -> u32 {
        let high = r.next_u32() << 16;
        high | pick(r, &[0, 1, 2, 2, 2, 3, 0xffff, 0x7fff, 0x8000])
    }

    /// The constructor: the game's image (`.lit4`, the up vector and the zero vector), the
    /// definition (type as a halfword under random bits, `BoostTime`, drag, maximum speed, the
    /// direction), the instance with its matrix, the application manager with its tick rate; one
    /// seed in two with the two vectors and the speed scale random. The pokes at the base
    /// constructor's call change the instance, the manager (its rate, the pointer to it) and the
    /// definition: they are read after it.
    fn ctor_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        elf_image(c);
        fill(c, r, THIS, 0x20);
        fill(c, r, DEF, 0x10);
        fill(c, r, APPMAN, 0x10);
        fill(c, r, APPMAN2, 0x10);
        put32(c, GAME_GP + GP_APP_MAN, APPMAN);
        let (hz, hz2) = (pick(r, &HZ), pick(r, &HZ));
        put32(c, APPMAN + APP_MAN_TIMER_HZ, hz);
        put32(c, APPMAN2 + APP_MAN_TIMER_HZ, hz2);
        let ty = def_type_word(r);
        put32(c, DEF + DEF_TYPE, ty);
        let (time, drag, speed) = (float(r), float(r), float(r));
        put32(c, DEF + DEF_BOOST_TIME, time);
        put32(c, DEF + DEF_DRAG, drag);
        put32(c, DEF + DEF_MAX_SPEED, speed);
        put_direction(c, r);
        if seed % 2 == 1 {
            for addr in [T4VECT_ZERO, T4VECT_Y_AXIS] {
                let q = [float(r), float(r), float(r), float(r)];
                put_vec(c, addr, q);
            }
            let speed_scale = float(r);
            put32(c, GAME_GP - GP_SPEED_SCALE, speed_scale);
        }
        put32(c, THIS + NODE_INSTANCE, INST);
        for inst in [INST, INST2] {
            for k in 0..16 {
                let v = float(r);
                put32(c, inst + INSTANCE_MATRIX + 4 * k, v);
            }
        }
        put_pokes(c, r, 1, &|r| match r.next_u32() % 7 {
            0 => (THIS + NODE_INSTANCE, INST2),
            1 => (APPMAN + APP_MAN_TIMER_HZ, pick(r, &HZ)),
            2 => (GAME_GP + GP_APP_MAN, APPMAN2),
            3 => (DEF + DEF_TYPE, def_type_word(r)),
            4 => (
                DEF + DEF_DIRECTION + 4 * (r.next_u32() % 3),
                pick(r, &[0, 0x3f80_0000, 0xbf80_0000]),
            ),
            5 => {
                let word = [DEF_BOOST_TIME, DEF_DRAG, DEF_MAX_SPEED][(r.next_u32() % 3) as usize];
                (DEF + word, float(r))
            }
            _ => (GAME_GP - GP_SPEED_SCALE, float(r)),
        });
        let w = r.next_u32();
        let (this, def) = (reg(r, THIS, w & 1 != 0), reg(r, DEF, w & 2 != 0));
        let (bucket, node_type, instance) = (word64(r), word64(r), word64(r));
        set_args(c, &[this, bucket, node_type, instance, def]);
    }

    /// The constructor's result (the whole `v0`) into guest RAM, where the harness compares it.
    fn keep_result(c: &mut Cpu, ra: u32) {
        if c.pc == ra {
            let v = c.g[V0][0];
            put64(c, RESULT, v);
        }
    }

    fn old_ctor(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        ssx3_ee::s11::f_00341388__generated(c);
        keep_result(c, ra);
    }

    fn typed_ctor(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        a_boost_node_ctor(c);
        keep_result(c, ra);
    }

    // --- The tests. ---------------------------------------------------------------------------

    // Branches: the cell's instance list and object list of none to many items (a head empty on
    // one draw in four, the chains following random forward links; the instances to the instance
    // callback, then the objects to the object callback, each with the query whole), the eight
    // child slots empty or not (each non-empty one to the subtree walk with the query whole,
    // the children read in order, after the previous call returned). The cell and the query are
    // on random halves of doublewords with a non-zero high word. Six scripted pokes change what
    // a callee could: an item's link (the next item is read after the callback returned), a child
    // slot (a later child is read after the previous call), a list head (the object list is read
    // after the instance loop). On some seeds a fake unwinds at a chosen call (nothing runs
    // after it). Not compared: cycle counts, the stale `a2`/`a3` of the callbacks, `v0`.
    #[test]
    fn cell_collide_volume_subtree_boundary() {
        run(
            0x0034_0fa0,
            ssx3_ee::s11::f_00340fa0__generated,
            a_cell_collide_volume_subtree,
            SEEDS,
            12,
            &walk,
        );
        covered(&[0, 1, 2, 3, 4, 5, 6, 7, B_INSTANCE, B_OBJECT]);
    }

    // Branches: as the volume walk without the instance list (the object list to the extended
    // object callback with the context whole, then the eight children): the instance fake is
    // never called, the old body does not read that list either.
    #[test]
    fn cell_collide_objects_subtree_boundary() {
        run(
            0x0034_10c0,
            ssx3_ee::s11::f_003410c0__generated,
            a_cell_collide_objects_subtree,
            SEEDS,
            12,
            &walk,
        );
        covered(&[0, 1, 2, 3, 4, 5, 6, 7, B_OBJECT_EX]);
        assert!(
            SEEN.with(|s| s.get()) & (1u64 << B_INSTANCE | 1u64 << B_OBJECT) == 0,
            "the object walk called a volume callback"
        );
    }

    // Branches: the one call, `Collision_StaticInit(1, 0xffff)` (the other registers are not
    // compared: the callee takes two); on some seeds the call unwinds.
    #[test]
    fn collision_global_ctors_boundary() {
        run(
            0x0034_1368,
            ssx3_ee::s11::f_00341368__generated,
            a_collision_global_ctors,
            60,
            1,
            &|_, _, _| {},
        );
        covered(&[B_STATIC]);
    }

    // Branches: the base constructor first (all eight argument registers whole, journaled); then
    // the manager and the definition are read after it (pokes change the instance, the manager,
    // its rate, the type, a direction component, `BoostTime`, the drag, the maximum speed, the
    // speed scale); the type as a halfword (0, 1, 2, 3, -1, 0x7fff, -0x8000 under random upper
    // bits); the tick rate (0, 1, 30, 60, 120, -1 and the extremes: the conversion of
    // `BoostTime * rate` saturates and truncates); the direction zero (with the up vector for a
    // type 2, the zero vector for the others, the two vectors random on odd seeds), one component
    // non-zero (each axis), all non-zero, a denormal, tiny (the squared length underflows) or huge
    // (it overflows): normalised through RSQRT; the time left (0 for the type 0, the total
    // otherwise); the type 2 (the vector flipped through the instance matrix, the maximum speed
    // negated). The result is `this` whole (a0 on random halves of doublewords). Classified at
    // the fake after the pokes (`classify_ctor`).
    #[test]
    fn boost_node_ctor_boundary() {
        run(0x0034_1388, old_ctor, typed_ctor, 300, 1, &ctor_fixture);
        covered(&[
            B_CTOR,
            B_CTOR + 1,
            B_CTOR + 2,
            B_CTOR + 3,
            B_CTOR + 4,
            B_CTOR + 5,
            B_CTOR + 6,
            B_CTOR + 7,
            B_CTOR + 8,
        ]);
    }

    // Branches: `getVelocity` through the v-table (the adjustment as a halfword, `a0` the object
    // plus it; answered with a pointer on random halves of doublewords, to a quad of the pool or to
    // the node's own vector), the vector all three components zero (`0` and `-0`: the velocity is
    // normalised) or not, a type 2 node (skipped when the velocity along the vector is negative,
    // else the maximum speed) and the other types (skipped when the room, maximum speed minus
    // along, is not positive, else the room); the drag, the real `World_GetSecondsPerTick`, the
    // vector stored in the frame and handed to `applyBoost` through the v-table read again (the
    // pokes swap the v-table and its adjustment, change the node's words, a velocity lane after
    // `getVelocity` returned, the tick). The journal has the quad `applyBoost` received. A fake
    // unwinds at a chosen call on some seeds.
    #[test]
    fn boost_node_apply_boost_boundary() {
        run(
            0x0034_1818,
            ssx3_ee::s11::f_00341818__generated,
            a_boost_node_apply_boost,
            SEEDS,
            2,
            &node_fixture,
        );
        covered(&[
            B_APPLIED,
            B_APPLIED + 1,
            B_SKIPPED,
            B_SKIPPED + 1,
            B_ZERO_DIR,
        ]);
    }

    // Branches: the velocity along the modifier's direction against its limit: skipped when the
    // room is not positive, else direction * room * gain * tick to `applyBoost` through the
    // v-table; the pokes as for the node (the words are the modifier's).
    #[test]
    fn boost_modifier_v07_boundary() {
        run(
            0x0034_2a88,
            ssx3_ee::s11::f_00342a88__generated,
            a_boost_modifier_v07,
            SEEDS,
            2,
            &modifier_fixture,
        );
        covered(&[B_APPLIED, B_SKIPPED]);
    }
}
