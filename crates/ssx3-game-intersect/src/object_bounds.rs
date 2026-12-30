//! `object_bounds`: native object-bound queries (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-object-bounds`): the `hasBoundBox` / `getBoundBox` methods of the world objects
//! (`cMoveNode`, `cWorldObj`, `cFlexBridgeNode`, `cFloatingNode`), the modifier block's
//! `GetTransformBounds` they forward to, and the seven `GetTransformBounds` methods of the
//! modifier classes (slot 12 of the modifier v-table) it dispatches to.
//!
//! The objects keep their guest layout where the register-level callers (the collision visitors
//! and the v-table users) read them, through the named offsets below.
//! `ModifierBlock_GetTransformBounds` finds the method as the old body did: the root transform
//! of the block, its v-table, the slot's signed `this` adjustment and method; a block without a
//! root transform has no bounds (a null result), and the method's whole 64-bit `v0` is handed
//! on. The `this` of the method is the root plus the adjustment (a pointer into the object).
//!
//! The three forwarding wrappers (`ModObj_v44`, `ModObj_v45`, `Floating_v45`) call
//! `ModifierBlock_GetTransformBounds` by its address: its old body is still installed, and a
//! call through the function table keeps the callee's call log and its override slot as the
//! register-level callers see them. Once the old body is deleted these become direct calls.
//!
//! Not reproduced on purpose: the cycle charges, the 0x10-byte frame with the saved `ra`, the
//! scratch values the old bodies left in `v1`/`a1`/`a2`/`a3` (the bound-box methods read only
//! `this`), and in `ModObj_v44` the `sltu` the compiler used for "nonzero" (the typed side
//! compares the whole register to zero).

use crate::abi::set_ret;
use crate::call::Unwound;
use crate::mod_state::{block_of, transform_of};
use crate::transform_modifiers::MultiSplineModifier;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, RA, SP, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::obj_node::{MAGNET_BOX_AT, MODIFIER_BOX_AT, NODE_BOX_AT};

type R<T> = Result<T, Unwound>;

// --- Layout. -------------------------------------------------------------------------------------

/// The v-table pointer of every object.
const OBJECT_VTABLE: u32 = 0x00;
/// The modifier v-table's `GetTransformBounds` entry (slot 12 of 8-byte entries): a signed
/// halfword `this` adjustment, a padding halfword, the method.
const VTABLE_GET_BOUND_BOX: u32 = 12 * 8;
/// `cFloatingNode::Info` (`tFloatBoundBoxInfo*`), the bounds of a floating node without modifiers.
const FLOATING_INFO: u32 = 0x78;
/// `cFlexBridgeNode::BoundBox`.
const FLEX_BRIDGE_BOUND_BOX: u32 = 0x90;
/// `cPositionModifier::BoundBox`, `cAvaSplineModifier::BoundBox`, `cSplineModifier::BoundBox`
/// (`MODIFIER_BOX_AT`), `cMagnetModifier::BoundBox` (`MAGNET_BOX_AT`) and a multi-spline node's
/// `BoundBox` (`NODE_BOX_AT`): the `tBoundBox` parts keyed at these addresses (`obj_node`). The
/// methods hand out the address; the readers use `read_box`.
const POSITION_BOUND_BOX: u32 = MODIFIER_BOX_AT;
const MAGNET_BOUND_BOX: u32 = MAGNET_BOX_AT;
const AVA_SPLINE_BOUND_BOX: u32 = MODIFIER_BOX_AT;
const SPLINE_BOUND_BOX: u32 = MODIFIER_BOX_AT;
const MULTI_SPLINE_NODE_BOUND_BOX: u32 = NODE_BOX_AT;
/// `cRollerModifier::BoundBox`.
const ROLLER_BOUND_BOX: u32 = 0x220;

/// `ModifierBlock_GetTransformBounds`, called by address (see the module comment).
const MODIFIER_BLOCK_GET_TRANSFORM_BOUNDS: u32 = 0x0035_2b88;

// --- Calls. --------------------------------------------------------------------------------------

/// Call the guest method at `f` with `this` (a whole register) and no other arguments; its whole
/// `v0`.
fn call_this(c: &mut Cpu, f: u32, this: u64) -> R<u64> {
    Ok(icall(c, f, &Args::whole_zeroed(&[this], 4))?.v0)
}

/// A method found through a v-table: the method's address and its `this`.
struct Method {
    entry: u32,
    this: u32,
}

/// The bound-box method of the block's root transform; none if the block has no root transform.
fn bound_box_method(c: &mut Cpu, block: u32) -> Option<Method> {
    let root = transform_of(c, block) as u32;
    if root == 0 {
        return None;
    }
    let vtable = c.lw(root.wrapping_add(OBJECT_VTABLE)) as u32;
    let adjust = c.lh(vtable.wrapping_add(VTABLE_GET_BOUND_BOX)) as u32;
    let entry = c.lw(vtable.wrapping_add(VTABLE_GET_BOUND_BOX + 4)) as u32;
    Some(Method {
        entry,
        this: root.wrapping_add(adjust),
    })
}

/// `ModifierBlock::GetTransformBounds()`: what the root transform's `GetTransformBounds` says (a
/// whole register), null without a root transform.
fn modifier_block_get_transform_bounds(c: &mut Cpu, block: u32) -> R<u64> {
    match bound_box_method(c, block) {
        None => Ok(0),
        Some(m) => call_this(c, m.entry, sx(m.this)),
    }
}

/// The modifier block of a move node, if it has one.
fn move_node_modifier_block(c: &mut Cpu, this: u32) -> Option<u32> {
    match block_of(c, this) as u32 {
        0 => None,
        block => Some(block),
    }
}

/// `cMoveNode::hasBoundBox()`: whether the block's bounds are not null (the whole register).
fn move_node_has_bound_box(c: &mut Cpu, this: u32) -> R<bool> {
    let Some(block) = move_node_modifier_block(c, this) else {
        return Ok(false);
    };
    let bounds = call_this(c, MODIFIER_BLOCK_GET_TRANSFORM_BOUNDS, sx(block))?;
    Ok(bounds != 0)
}

/// `cMoveNode::getBoundBox()`: the block's bounds (a whole register), null without a block.
fn move_node_get_bound_box(c: &mut Cpu, this: u32) -> R<u64> {
    let Some(block) = move_node_modifier_block(c, this) else {
        return Ok(0);
    };
    call_this(c, MODIFIER_BLOCK_GET_TRANSFORM_BOUNDS, sx(block))
}

/// `cWorldObj::hasBoundBox()`.
fn world_obj_has_bound_box(_this: u32) -> bool {
    false
}

/// `cWorldObj::getBoundBox()`.
fn world_obj_get_bound_box(_this: u32) -> u32 {
    0
}

/// `cTransformModifier::GetTransformBounds()`: a plain transform has none.
fn transform_modifier_get_transform_bounds(_this: u32) -> u32 {
    0
}

/// `cFlexBridgeNode::hasBoundBox()`.
fn flex_bridge_has_bound_box(_this: u32) -> bool {
    true
}

/// `cFlexBridgeNode::getBoundBox()`: its embedded `BoundBox`.
fn flex_bridge_get_bound_box(this: u32) -> u32 {
    this.wrapping_add(FLEX_BRIDGE_BOUND_BOX)
}

/// `cFloatingNode::hasBoundBox()`.
fn floating_has_bound_box(_this: u32) -> bool {
    true
}

/// `cFloatingNode::getBoundBox()`: the modifier block's bounds (a whole register) when it has a
/// block, else its `Info` pointer.
fn floating_get_bound_box(c: &mut Cpu, this: u32) -> R<u64> {
    match move_node_modifier_block(c, this) {
        Some(block) => call_this(c, MODIFIER_BLOCK_GET_TRANSFORM_BOUNDS, sx(block)),
        None => Ok(c.lw(this.wrapping_add(FLOATING_INFO))),
    }
}

/// `cPositionModifier::GetTransformBounds()`: its embedded `BoundBox`.
fn position_modifier_get_transform_bounds(this: u32) -> u32 {
    this.wrapping_add(POSITION_BOUND_BOX)
}

/// `cMagnetModifier::GetTransformBounds()`: its embedded `BoundBox`.
fn magnet_modifier_get_transform_bounds(this: u32) -> u32 {
    this.wrapping_add(MAGNET_BOUND_BOX)
}

/// `cAvaSplineModifier::GetTransformBounds()`: its embedded `BoundBox`.
fn ava_spline_modifier_get_transform_bounds(this: u32) -> u32 {
    this.wrapping_add(AVA_SPLINE_BOUND_BOX)
}

/// `cSplineModifier::GetTransformBounds()`: its embedded `BoundBox`.
fn spline_modifier_get_transform_bounds(this: u32) -> u32 {
    this.wrapping_add(SPLINE_BOUND_BOX)
}

/// `cMultiSplineModifier::GetTransformBounds()`: the `BoundBox` of its first node.
fn multi_spline_modifier_get_transform_bounds(c: &mut Cpu, this: u32) -> u32 {
    let nodes = c.read_object(this, |m: &MultiSplineModifier| m.nodes);
    nodes.wrapping_add(MULTI_SPLINE_NODE_BOUND_BOX)
}

/// `cRollerModifier::GetTransformBounds()`: its embedded `BoundBox`.
fn roller_modifier_get_transform_bounds(this: u32) -> u32 {
    this.wrapping_add(ROLLER_BOUND_BOX)
}

// --- Adapters. -----------------------------------------------------------------------------------

fn a_modifier_block_get_transform_bounds(c: &mut Cpu) {
    adapt(c, e_modifier_block_get_transform_bounds)
}

fn e_modifier_block_get_transform_bounds(c: &mut Cpu, a: &Args) -> Done {
    let block = a.w(0);
    Ok(Out::raw(modifier_block_get_transform_bounds(c, block)?))
}

fn a_mod_obj_v44(c: &mut Cpu) {
    adapt(c, e_mod_obj_v44)
}

fn e_mod_obj_v44(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    Ok(Out::raw(move_node_has_bound_box(c, this).map(u64::from)?))
}

fn a_mod_obj_v45(c: &mut Cpu) {
    adapt(c, e_mod_obj_v45)
}

fn e_mod_obj_v45(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    Ok(Out::raw(move_node_get_bound_box(c, this)?))
}

fn a_world_obj_v44(c: &mut Cpu) {
    adapt(c, e_world_obj_v44)
}

fn e_world_obj_v44(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    set_ret(c, u32::from(world_obj_has_bound_box(this)));
    Ok(Out::VOID)
}

fn a_world_obj_v45(c: &mut Cpu) {
    adapt(c, e_world_obj_v45)
}

fn e_world_obj_v45(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    set_ret(c, world_obj_get_bound_box(this));
    Ok(Out::VOID)
}

fn a_transform_modifier_get_transform_bounds(c: &mut Cpu) {
    adapt(c, e_transform_modifier_get_transform_bounds)
}

fn e_transform_modifier_get_transform_bounds(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    set_ret(c, transform_modifier_get_transform_bounds(this));
    Ok(Out::VOID)
}

fn a_flex_bridge_v44(c: &mut Cpu) {
    adapt(c, e_flex_bridge_v44)
}

fn e_flex_bridge_v44(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    set_ret(c, u32::from(flex_bridge_has_bound_box(this)));
    Ok(Out::VOID)
}

fn a_flex_bridge_v45(c: &mut Cpu) {
    adapt(c, e_flex_bridge_v45)
}

fn e_flex_bridge_v45(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    set_ret(c, flex_bridge_get_bound_box(this));
    Ok(Out::VOID)
}

fn a_floating_v44(c: &mut Cpu) {
    adapt(c, e_floating_v44)
}

fn e_floating_v44(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    set_ret(c, u32::from(floating_has_bound_box(this)));
    Ok(Out::VOID)
}

fn a_floating_v45(c: &mut Cpu) {
    adapt(c, e_floating_v45)
}

fn e_floating_v45(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    Ok(Out::raw(floating_get_bound_box(c, this)?))
}

fn a_position_modifier_get_transform_bounds(c: &mut Cpu) {
    adapt(c, e_position_modifier_get_transform_bounds)
}

fn e_position_modifier_get_transform_bounds(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    set_ret(c, position_modifier_get_transform_bounds(this));
    Ok(Out::VOID)
}

fn a_magnet_modifier_get_transform_bounds(c: &mut Cpu) {
    adapt(c, e_magnet_modifier_get_transform_bounds)
}

fn e_magnet_modifier_get_transform_bounds(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    set_ret(c, magnet_modifier_get_transform_bounds(this));
    Ok(Out::VOID)
}

fn a_ava_spline_modifier_get_transform_bounds(c: &mut Cpu) {
    adapt(c, e_ava_spline_modifier_get_transform_bounds)
}

fn e_ava_spline_modifier_get_transform_bounds(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    set_ret(c, ava_spline_modifier_get_transform_bounds(this));
    Ok(Out::VOID)
}

fn a_spline_modifier_get_transform_bounds(c: &mut Cpu) {
    adapt(c, e_spline_modifier_get_transform_bounds)
}

fn e_spline_modifier_get_transform_bounds(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    set_ret(c, spline_modifier_get_transform_bounds(this));
    Ok(Out::VOID)
}

fn a_multi_spline_modifier_get_transform_bounds(c: &mut Cpu) {
    adapt(c, e_multi_spline_modifier_get_transform_bounds)
}

fn e_multi_spline_modifier_get_transform_bounds(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    Ok(Out::word(multi_spline_modifier_get_transform_bounds(
        c, this,
    )))
}

fn a_roller_modifier_get_transform_bounds(c: &mut Cpu) {
    adapt(c, e_roller_modifier_get_transform_bounds)
}

fn e_roller_modifier_get_transform_bounds(c: &mut Cpu, a: &Args) -> Done {
    let this = a.w(0);
    set_ret(c, roller_modifier_get_transform_bounds(this));
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0035_2b88,
        a_modifier_block_get_transform_bounds,
        "ModifierBlock_GetTransformBounds",
    ),
    (0x0035_69d0, a_mod_obj_v44, "ModObj_v44"),
    (0x0035_6a00, a_mod_obj_v45, "ModObj_v45"),
    (0x0036_0a10, a_world_obj_v44, "WorldObj_v44"),
    (0x0036_0a18, a_world_obj_v45, "WorldObj_v45"),
    (
        0x0036_0b80,
        a_transform_modifier_get_transform_bounds,
        "TransformModifier_GetTransformBounds",
    ),
    (0x0036_1568, a_flex_bridge_v44, "FlexBridge_v44"),
    (0x0036_1570, a_flex_bridge_v45, "FlexBridge_v45"),
    (0x0036_1770, a_floating_v44, "Floating_v44"),
    (0x0036_1778, a_floating_v45, "Floating_v45"),
    (
        0x0036_1910,
        a_position_modifier_get_transform_bounds,
        "PositionModifier_GetTransformBounds",
    ),
    (
        0x0036_1a28,
        a_magnet_modifier_get_transform_bounds,
        "MagnetModifier_GetTransformBounds",
    ),
    (
        0x0036_1ad8,
        a_ava_spline_modifier_get_transform_bounds,
        "AvaSplineModifier_GetTransformBounds",
    ),
    (
        0x0036_1b58,
        a_spline_modifier_get_transform_bounds,
        "SplineModifier_GetTransformBounds",
    ),
    (
        0x0036_1be0,
        a_multi_spline_modifier_get_transform_bounds,
        "MultiSplineModifier_GetTransformBounds",
    ),
    (
        0x0036_1d18,
        a_roller_modifier_get_transform_bounds,
        "RollerModifier_GetTransformBounds",
    ),
];

// --- Tests. --------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::maybe_stale;
    use crate::difftest::{DATA, Rng, fill};
    use crate::mod_state::{ModPart, ModifierBlock};

    /// The typed words as the guest lays them out.
    const MULTI_SPLINE_NODES: u32 = 0x3c;
    const BLOCK_ROOT_TRANSFORM: u32 = 0x00;
    const MOVE_NODE_MODIFIER_BLOCK: u32 = 0x1c;

    const SEEDS: u32 = 300;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x82a0;
    const MAGIC: u32 = 0x5e0a_002a;
    /// The call counter, the switch that makes the fakes unwind, the script of answers (8 whole
    /// registers), the journal (one 0x10-byte slot per fake call: a tag, the whole `a0` at +0x08)
    /// and the words the wrappers store the outcome in (`v0`, `pc`, and `sp`/`ra` after a normal
    /// return).
    const COUNTER: u32 = DATA + 0x10000;
    const UNWIND: u32 = DATA + 0x10010;
    const SCRIPT: u32 = DATA + 0x10040;
    const JOURNAL: u32 = DATA + 0x10100;
    const RESULT: u32 = DATA + 0x10200;
    /// Fixture data: the blocks, the one modifier v-table, the objects, the root transforms.
    const BLOCKS: u32 = DATA + 0x11000;
    const VTABLE: u32 = DATA + 0x12000;
    const OBJECTS: u32 = DATA + 0x13000;
    const ROOTS: u32 = DATA + 0x30000;

    /// The seven modifier classes' `GetTransformBounds` (the same interface: slot 12).
    const GETTERS: [u32; 7] = [
        0x0036_0b80,
        0x0036_1910,
        0x0036_1a28,
        0x0036_1ad8,
        0x0036_1b58,
        0x0036_1be0,
        0x0036_1d18,
    ];
    /// The `this` adjustments: zero, positive, negative, and the halfword's extremes.
    const DELTAS: [i16; 8] = [0, 4, 0x10, 0x7ffc, -0x10, -0x8000, -4, 0x20];
    /// Answers whose whole register matters: low word zero with the upper word set, all ones,
    /// negative words, a pointer.
    const WIDE: [u64; 8] = [
        0,
        1,
        0x1_0000_0000,
        0xffff_ffff_0000_0000,
        !0,
        0x8000_0000,
        0xffff_ffff_8000_0000,
        0x1234_5678_9abc_def0,
    ];

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn put64(c: &mut Cpu, at: u32, v: u64) {
        c.bus.write64(at, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pick64(r: &mut Rng, of: &[u64]) -> u64 {
        of[r.next_u32() as usize % of.len()]
    }

    /// An argument register for the low word `v`: sign-extended, one time in four with a random
    /// upper half (the bodies use the low word of a pointer argument only).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 4 {
            0 => (r.next_u32() as u64) << 32 | v as u64,
            _ => sx(v),
        }
    }

    // --- The fakes. ------------------------------------------------------------------------------

    /// A fake call: journal the tag and the whole `a0`, answer the next scripted register (a
    /// whole `v0`), return (or unwind when the switch is on).
    fn answer(c: &mut Cpu, tag: u32) {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n + 1);
        let at = JOURNAL + 0x10 * (n % 16);
        put32(c, at, tag);
        let a0 = c.g[A0][0];
        put64(c, at + 8, a0);
        let v0 = c.bus.read64(SCRIPT + 8 * (n % 8));
        c.g[V0][0] = v0;
        let unwind = c.bus.read32(UNWIND) != 0;
        c.pc = if unwind {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    /// The block's method. Gate off, its typed body on both sides, as in the game: the generated
    /// one would read the memory of a live block. No other test of this crate hooks the slot.
    fn fake_modifier_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return a_modifier_block_get_transform_bounds(c);
        }
        answer(c, 1);
    }

    fn hook_modifier_block() {
        hook(0x0035_2b88, fake_modifier_block);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $tag:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    answer(c, $tag);
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_transform_modifier s12 OVERRIDE_00360B80 f_00360b80__generated 2;
        fake_position_modifier s12 OVERRIDE_00361910 f_00361910__generated 3;
        fake_magnet_modifier s12 OVERRIDE_00361A28 f_00361a28__generated 4;
        fake_ava_spline_modifier s12 OVERRIDE_00361AD8 f_00361ad8__generated 5;
        fake_spline_modifier s12 OVERRIDE_00361B58 f_00361b58__generated 6;
        fake_multi_spline_modifier s12 OVERRIDE_00361BE0 f_00361be0__generated 7;
        fake_roller_modifier s12 OVERRIDE_00361D18 f_00361d18__generated 8;
    }

    // --- The fixtures. ---------------------------------------------------------------------------

    /// Wrappers that store the outcome the oracle compares (it compares RAM, not registers): the
    /// whole `v0`, where the function went, and the stack and return registers once it returned
    /// (an unwound body leaves them in its own state).
    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0];
                ($f)(c);
                let (v0, pc, sp, ra_now) = (c.g[V0][0], c.pc, c.g[SP][0], c.g[RA][0]);
                put64(c, RESULT, v0);
                put64(c, RESULT + 8, pc as u64);
                if pc == ra as u32 {
                    put64(c, RESULT + 0x10, sp);
                    put64(c, RESULT + 0x18, ra_now);
                }
            }
        };
    }

    /// The scripted answers of the fakes: whole registers.
    fn script(c: &mut Cpu, r: &mut Rng) {
        for k in 0..8 {
            let v = pick64(r, &WIDE);
            put64(c, SCRIPT + 8 * k, v);
        }
    }

    /// Whether the fakes answer in place of the real methods: one block in three.
    fn wide(seed: u32) -> bool {
        (seed / 7) % 3 == 2
    }

    /// A modifier block for `seed`: its root transform's class (the getter in slot 12, with
    /// other getters of the same interface in the neighbouring slots), the `this` adjustment, the
    /// words around, and no root transform on one seed in 13. Returns the block's address.
    fn modifier_block(c: &mut Cpu, r: &mut Rng, seed: u32) -> u32 {
        let class = seed as usize % GETTERS.len();
        let delta = DELTAS[(seed / 21) as usize % DELTAS.len()];
        let block = BLOCKS + 0x20 * (seed % 8);
        let root = ROOTS + 0x40 * (seed % 8);
        let this = root.wrapping_add(delta as i32 as u32);
        fill(c, r, block, 8);
        fill(c, r, root, 0x10);
        fill(c, r, this, 0x10);
        let random = r.next_u32();
        let nodes = pick(r, &[0, 0xffff_ffd0, 0x8000_0000, 0x7fff_ffd0, random]);
        put32(c, this + MULTI_SPLINE_NODES, nodes);
        fill(c, r, VTABLE, 0x20);
        let entry = |delta: i16, padding: u32| u32::from(delta as u16) | (padding << 16);
        let slot = VTABLE + VTABLE_GET_BOUND_BOX;
        let (before, padding, after) = (r.next_u32(), r.next_u32(), r.next_u32());
        put32(c, slot - 8, entry(0x20, before));
        put32(c, slot - 4, GETTERS[(class + 1) % GETTERS.len()]);
        put32(c, slot, entry(delta, padding));
        put32(c, slot + 4, GETTERS[class]);
        put32(c, slot + 8, entry(-0x20, after));
        put32(c, slot + 12, GETTERS[(class + 2) % GETTERS.len()]);
        put32(c, root + OBJECT_VTABLE, VTABLE);
        let root_transform = if seed % 13 == 12 { 0 } else { root };
        put32(c, block + BLOCK_ROOT_TRANSFORM, root_transform);
        maybe_stale::<ModifierBlock>(c, r, block);
        block
    }

    /// Open the gate and, on one armed seed in ten, make the fakes unwind.
    fn armed(c: &mut Cpu, seed: u32) {
        arm(c);
        if seed % 10 == 9 {
            put32(c, UNWIND, 1);
        }
    }

    /// A `this` for the methods that do not read the object: addresses near the wrap, or the
    /// object.
    fn wild(seed: u32, object: u32) -> u32 {
        const THIS: [u32; 6] = [
            0,
            0x7fff_ff00,
            0x8000_0000,
            0xffff_ff80,
            0xffff_fe00,
            0xffff_ffff,
        ];
        match seed % 8 {
            k @ 0..=5 => THIS[k as usize],
            _ => object,
        }
    }

    /// A leaf method on its own: the object's words random (the node pointer at +0x3c from a set
    /// of edge values), `this` at one of the objects or, for the methods that do not read it, at
    /// a wild address, `a0` with a random upper half on one seed in four.
    fn leaf(entry: u32, typed: fn(&mut Cpu), reads: bool) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                let object = OBJECTS + 0x100 * (seed % 16);
                fill(c, &mut r, object, 0x40);
                let random = r.next_u32();
                let nodes = pick(
                    &mut r,
                    &[
                        0,
                        0xffff_ffd0,
                        0xffff_fff0,
                        0x7fff_ffd0,
                        0x8000_0000,
                        random,
                    ],
                );
                put32(c, object + MULTI_SPLINE_NODES, nodes);
                if reads {
                    crate::difftest::adopt_stale::<MultiSplineModifier>(c, object);
                }
                let this = if reads { object } else { wild(seed, object) };
                c.g[A0][0] = junk(&mut r, this);
            },
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! leaf_test {
        ($name:ident, $old:expr, $typed:expr, $entry:expr, $reads:expr) => {
            #[test]
            fn $name() {
                wrapped!(typed, $typed);
                leaf($entry, typed, $reads);
            }
        };
    }

    /// A move node (or floating node) for `seed`: random words, the modifier block at +0x1c (none
    /// on one seed in six, else a block as `modifier_block` builds it), the `Info` pointer at
    /// +0x78 (null, high bit, all ones, a pointer or random), the script; on odd seeds the gate
    /// is open: the block's bounds are the scripted whole answers (and the fakes unwind on some
    /// seeds), on even seeds the real block and getters answer.
    fn wrapper(entry: u32, typed: fn(&mut Cpu)) {
        fakes::boundary(typed, SEEDS, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            hook_modifier_block();
            let object = OBJECTS + 0x100 * (seed % 16);
            fill(c, &mut r, object, 0x40);
            let block = if seed % 6 == 0 {
                0
            } else {
                modifier_block(c, &mut r, seed)
            };
            put32(c, object + MOVE_NODE_MODIFIER_BLOCK, block);
            let random = r.next_u32();
            let info = pick(&mut r, &[0, 0x8000_0000, 0xffff_ffff, ROOTS, random]);
            put32(c, object + FLOATING_INFO, info);
            script(c, &mut r);
            if seed % 2 == 1 {
                armed(c, seed);
            }
            c.g[A0][0] = junk(&mut r, object);
            maybe_stale::<ModPart>(c, &mut r, object);
        });
    }

    // --- The tests. ------------------------------------------------------------------------------

    wrapped!(typed_modifier_block, a_modifier_block_get_transform_bounds);

    // Branches: no root transform (seed % 13 == 12: null result); a root transform, the method of
    // each of the seven classes (seed % 7) through slot 12 (the neighbouring slots hold other
    // classes' getters at other adjustments) with the eight adjustments (zero, positive, negative,
    // the halfword's extremes), real getters (their `this + offset`, and the node pointer read at
    // `this + 0x3c` for the multi-spline class, are the result) and, one block in three, fakes in
    // their place (the whole `a0` journaled, a whole scripted `v0` handed on; on one armed seed in
    // ten the callee unwinds and the body must stop). `a0` has a random upper half on one seed in
    // four.
    #[test]
    fn modifier_block_get_transform_bounds_boundary() {
        fakes::boundary(typed_modifier_block, SEEDS, &|c, seed| {
            let entry: u32 = 0x0035_2b88;
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            let block = modifier_block(c, &mut r, seed);
            script(c, &mut r);
            if wide(seed) {
                armed(c, seed);
            }
            c.g[A0][0] = junk(&mut r, block);
        });
    }

    wrapped!(typed_mod_obj_v44, a_mod_obj_v44);

    // Branches: no modifier block (seed % 6 == 0: false); a block, answered by the real chain
    // (even seeds: the real `ModifierBlock_GetTransformBounds` and getters, nonzero unless the
    // class is the plain transform or the block has no root) or by the scripted whole registers
    // (odd seeds: zero, one, low word zero with the upper word set, all ones: "nonzero" is the
    // whole register; one armed seed in ten unwinds and the result stays the callee's).
    #[test]
    fn mod_obj_v44_boundary() {
        wrapper(0x0035_69d0, typed_mod_obj_v44);
    }

    wrapped!(typed_mod_obj_v45, a_mod_obj_v45);

    // Branches: no modifier block (null); a block, real chain or scripted whole answers handed
    // on unchanged (as for `ModObj_v44`, without the nonzero test).
    #[test]
    fn mod_obj_v45_boundary() {
        wrapper(0x0035_6a00, typed_mod_obj_v45);
    }

    wrapped!(typed_floating_v45, a_floating_v45);

    // Branches: a block (the real chain or the scripted whole answers handed on, the `Info`
    // word untouched); no block (seed % 6 == 0): the `Info` word at +0x78 (null, high bit, all
    // ones, a pointer or random) sign-extended into `v0`.
    #[test]
    fn floating_v45_boundary() {
        wrapper(0x0036_1778, typed_floating_v45);
    }

    // The constant methods: no branches; `a0` junk (including addresses near the wrap, which the
    // methods ignore).
    leaf_test!(
        world_obj_v44_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_world_obj_v44,
        0x0036_0a10,
        false
    );
    leaf_test!(
        world_obj_v45_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_world_obj_v45,
        0x0036_0a18,
        false
    );
    leaf_test!(
        transform_modifier_get_transform_bounds_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_transform_modifier_get_transform_bounds,
        0x0036_0b80,
        false
    );
    leaf_test!(
        flex_bridge_v44_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_flex_bridge_v44,
        0x0036_1568,
        false
    );
    leaf_test!(
        floating_v44_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_floating_v44,
        0x0036_1770,
        false
    );

    // `this + offset`: no branches; `this` at the objects and at addresses near the wrap (the
    // sum wraps and is sign-extended), `a0` with a random upper half on one seed in four.
    leaf_test!(
        flex_bridge_v45_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_flex_bridge_v45,
        0x0036_1570,
        false
    );
    leaf_test!(
        position_modifier_get_transform_bounds_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_position_modifier_get_transform_bounds,
        0x0036_1910,
        false
    );
    leaf_test!(
        magnet_modifier_get_transform_bounds_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_magnet_modifier_get_transform_bounds,
        0x0036_1a28,
        false
    );
    leaf_test!(
        ava_spline_modifier_get_transform_bounds_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_ava_spline_modifier_get_transform_bounds,
        0x0036_1ad8,
        false
    );
    leaf_test!(
        spline_modifier_get_transform_bounds_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_spline_modifier_get_transform_bounds,
        0x0036_1b58,
        false
    );
    leaf_test!(
        roller_modifier_get_transform_bounds_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_roller_modifier_get_transform_bounds,
        0x0036_1d18,
        false
    );

    // The node array pointer at +0x3c plus 0x30: no branches; the pointer null, near the top
    // (the sum wraps), with the high bit, or random; the object's other words random.
    leaf_test!(
        multi_spline_modifier_get_transform_bounds_boundary,
        ssx3_game_base::difftest::fakes::deleted_body,
        a_multi_spline_modifier_get_transform_bounds,
        0x0036_1be0,
        true
    );
}
