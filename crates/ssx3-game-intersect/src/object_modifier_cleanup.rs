//! `object_modifier_cleanup`: how a modifier block lets go of what it owns (`docs/plans/single-loop.md`,
//! cluster n10, list `list-n10-modifier-cleanup`): `ModifierBlock_SetTransformBounds` (0x352bc0,
//! `tModifierBlock::setBoundBox`), `ModifierBlock_FreeTransform` (0x3530d0, `remTransformModifier`),
//! `ModifierBlock_FreeBoost` (0x353188, `remPhysicsModifier`), `ModifierBlock_FreeParticles`
//! (0x3531d0, `remEffectModifier`) and `ModifierBlock_FreeRailModifiers` (0x353300,
//! `remRailModifier`).
//!
//! The block and everything it owns keep their guest layout (register-level code still reads
//! them), through the named offsets below. Every call is a virtual call through a gcc 2.9x
//! v-table entry `{ i16 this adjustment; i16; u32 method }`: the method gets `this` plus the
//! signed adjustment (sign-extended into the whole register) and the object's v-table is read
//! when the call is made (after the calls before it: a destructor can change the objects that
//! follow). The ordering the old bodies had and these keep:
//!
//! - a list walk reads a link's `next` before the link's destructor runs and its v-table
//!   afterwards, link by link (the destructor deletes the link and can change what follows);
//!   the links and the block's two list heads are typed (`ModLink`, through the `obj_node`
//!   helpers: a link with no live object is the guest words), the link v-table and the rail id
//!   stay guest;
//! - the owner's word (`node`, the boost) is cleared after the destructor returned, not before
//!   and not only if the destructor left it alone; a callee that unwinds leaves it as it is;
//! - the rail modifier id is compared as a whole 64-bit register: `-1` (every register bit
//!   set) means all of them, the link's 32-bit id is sign-extended, so a zero-extended id never
//!   matches a negative link id. `setBoundBox` hands on the caller's whole `a1`.
//!
//! The virtual callees are the implementations of the slot in the closed v-table families (the
//! proof: `target/gate/native/n10/object-lifetimes/{targets.txt,targets-unresolved.log,
//! roots-resolved.log}`, `tools/argreads.py` call-return summaries with every indirect call
//! resolved through the v-table words of `SLUS_207.72`). They read only the registers the typed
//! bodies pass:
//!
//! | call | slot | implementations (v-tables) | read |
//! |---|---|---|---|
//! | root node `setBoundBox` | 13 (`+0x68`) | 0x360b88 (reads none), 0x361d00, 0x361bf0, 0x361b60, 0x361ae0, 0x361a30, 0x361918 (the eight root v-tables 0x4913f8, 0x48f250, 0x48f168, 0x48f080, 0x48f338, 0x48f420, 0x48f508, 0x48f5f0) | `a0`, `a1` |
//! | root node destructor | 1 (`+8`) | 0x360b00, 0x361b18, 0x35a250, 0x361c78, 0x361aa8, 0x3619e0, 0x361988, 0x3618c8 (the same eight v-tables) | `a0`, `a1` |
//! | boost (physics) destructor | 1 | 0x360c28, 0x361488 (v-tables 0x4913b8, 0x490898) | `a0`, `a1` |
//! | particle/effect link destructor | 1 | 0x360c98, 0x345828, 0x345ad0, 0x345e88, 0x346228 (v-tables 0x491340, 0x4912f8, 0x4912b0, 0x491268, 0x491220) | `a0`, `a1` |
//! | rail link destructor | 1 | 0x35bd70, 0x360d40 (v-tables 0x4911d0, 0x491200) | `a0`, `a1` |
//!
//! `a2`, `a3` and `t0`..`t3` are read by none of them. The old bodies left a stale `a2` (the
//! object) and the caller's `a3`/`t0`..`t3` there; the typed bodies pass `a2 = a3 = 0` and leave
//! `t0`..`t3` alone.
//!
//! Not reproduced on purpose: the cycle charges, the event checks at the heads of the list
//! loops, the stack frames and saved registers, the `v0` the functions leave (the last callee's:
//! they are `void`), the `p != 0` test inside the list loops (always true there: the loop only
//! continues with a non-null link) and the stale argument registers above.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::mod_state::{ModifierBlock, boost_of, transform_of};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{BLOCK_EFFECTS, BLOCK_RAILS, mod_link_next};

type R<T> = Result<T, Unwound>;

// --- Guest layouts. ------------------------------------------------------------------------------

/// The node's v-table word is its first word, the boost's is at +4.
const NODE_VTABLE: u32 = 0x00;
const BOOST_VTABLE: u32 = 0x04;
/// A list link: `next` (typed), the v-table word and, for a rail modifier, its id.
#[cfg(test)]
const LINK_NEXT: u32 = 0x00;
const LINK_VTABLE: u32 = 0x08;
const RAIL_LINK_ID: u32 = 0x30;
/// V-table entries are 8 bytes: slot 1 is the deleting destructor `(this, flags)`, slot 13
/// `setBoundBox(this, box)`.
const VT_DELETE: u32 = 0x08;
const VT_SET_BOUND_BOX: u32 = 0x68;
/// The flags of the deleting destructor: destruct and free.
const DESTRUCT_AND_FREE: u64 = 3;
/// The rail modifier id that means every rail modifier (the whole register).
const ALL_RAIL_MODIFIERS: u64 = !0;

fn at(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

// --- Virtual calls. ------------------------------------------------------------------------------

/// A method found through a v-table entry: its address and its `this` (the object plus the
/// entry's signed adjustment).
struct Method {
    entry: u32,
    this: u32,
}

/// The method in the v-table entry at `vtable + slot` for `object`.
fn method(c: &mut Cpu, object: u32, vtable: u32, slot: u32) -> Method {
    let adjust = c.lh(at(vtable, slot)) as u32;
    let entry = rd32(c, at(vtable, slot + 4));
    Method {
        entry,
        this: at(object, adjust),
    }
}

/// Call `m` as `(this, a1)`: `this` sign-extended, `a1` a whole register, nothing else passed.
fn call_method(c: &mut Cpu, m: Method, a1: u64) -> R<()> {
    c.g[A0][0] = sx(m.this);
    c.g[A1][0] = a1;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    call_ptr(c, m.entry, JOB_RA)
}

/// `object->~T(3)`: the deleting destructor of the object whose v-table word is at
/// `object + vtable_at`.
fn delete_object(c: &mut Cpu, object: u32, vtable_at: u32) -> R<()> {
    let vtable = rd32(c, at(object, vtable_at));
    let m = method(c, object, vtable, VT_DELETE);
    call_method(c, m, DESTRUCT_AND_FREE)
}

/// Delete every link of the list from `link` on: a link's `next` is read before its destructor
/// runs, its v-table after the destructors of the links before it.
fn delete_list(c: &mut Cpu, mut link: u32) -> R<()> {
    while link != 0 {
        let next = mod_link_next(c, link);
        delete_object(c, link, LINK_VTABLE)?;
        link = next;
    }
    Ok(())
}

// --- The functions. ------------------------------------------------------------------------------

/// `ModifierBlock_SetTransformBounds(block, box)` (`tModifierBlock::setBoundBox`): forward the box
/// (the caller's whole `a1`) to the root node's virtual `setBoundBox`, if the block has a node.
pub fn modifier_block_set_transform_bounds(c: &mut Cpu, block: u32, bound_box: u64) -> R<()> {
    let node = transform_of(c, block) as u32;
    if node != 0 {
        let vtable = rd32(c, at(node, NODE_VTABLE));
        let m = method(c, node, vtable, VT_SET_BOUND_BOX);
        call_method(c, m, bound_box)?;
    }
    Ok(())
}

/// `ModifierBlock_FreeTransform(block)` (`remTransformModifier`): delete the root node through its
/// virtual destructor and clear the block's word afterwards.
pub fn modifier_block_free_transform(c: &mut Cpu, block: u32) -> R<()> {
    let node = transform_of(c, block) as u32;
    if node != 0 {
        delete_object(c, node, NODE_VTABLE)?;
        c.with_view(block, |b: &mut ModifierBlock| b.transform = 0);
    }
    Ok(())
}

/// `ModifierBlock_FreeBoost(block)` (`remPhysicsModifier`): delete the boost modifier through its
/// virtual destructor and clear the block's word afterwards.
pub fn modifier_block_free_boost(c: &mut Cpu, block: u32) -> R<()> {
    let boost = boost_of(c, block) as u32;
    if boost != 0 {
        delete_object(c, boost, BOOST_VTABLE)?;
        c.with_view(block, |b: &mut ModifierBlock| b.boost = 0);
    }
    Ok(())
}

/// `ModifierBlock_FreeParticles(block)` (`remEffectModifier`): delete every link of the block's
/// particle/effect modifier list. The block's list word is the destructors' to change.
pub fn modifier_block_free_particles(c: &mut Cpu, block: u32) -> R<()> {
    let head = mod_link_next(c, at(block, BLOCK_EFFECTS));
    delete_list(c, head)
}

/// `ModifierBlock_FreeRailModifiers(block, id)` (`remRailModifier`): delete the first rail modifier
/// whose id (a sign-extended word) equals the whole register `id`, or every rail modifier when
/// `id` is `-1`.
pub fn modifier_block_free_rail_modifiers(c: &mut Cpu, block: u32, id: u64) -> R<()> {
    let head = mod_link_next(c, at(block, BLOCK_RAILS));
    if head == 0 {
        return Ok(());
    }
    if id == ALL_RAIL_MODIFIERS {
        return delete_list(c, head);
    }
    let mut link = head;
    while link != 0 {
        if c.lw(at(link, RAIL_LINK_ID)) == id {
            return delete_object(c, link, LINK_VTABLE);
        }
        link = mod_link_next(c, link);
    }
    Ok(())
}

// --- Adapters. -----------------------------------------------------------------------------------

/// Finish a `void` function that made calls: the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_modifier_block_set_transform_bounds(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (block, bound_box) = (arg(c, 0), arg64(c, 1));
    let r = modifier_block_set_transform_bounds(c, block, bound_box);
    done_void(c, ra, r);
}

fn a_modifier_block_free_transform(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let block = arg(c, 0);
    let r = modifier_block_free_transform(c, block);
    done_void(c, ra, r);
}

fn a_modifier_block_free_boost(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let block = arg(c, 0);
    let r = modifier_block_free_boost(c, block);
    done_void(c, ra, r);
}

fn a_modifier_block_free_particles(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let block = arg(c, 0);
    let r = modifier_block_free_particles(c, block);
    done_void(c, ra, r);
}

fn a_modifier_block_free_rail_modifiers(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (block, id) = (arg(c, 0), arg64(c, 1));
    let r = modifier_block_free_rail_modifiers(c, block, id);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0035_2bc0,
        a_modifier_block_set_transform_bounds,
        "ModifierBlock_SetTransformBounds",
    ),
    (
        0x0035_30d0,
        a_modifier_block_free_transform,
        "ModifierBlock_FreeTransform",
    ),
    (
        0x0035_3188,
        a_modifier_block_free_boost,
        "ModifierBlock_FreeBoost",
    ),
    (
        0x0035_31d0,
        a_modifier_block_free_particles,
        "ModifierBlock_FreeParticles",
    ),
    (
        0x0035_3300,
        a_modifier_block_free_rail_modifiers,
        "ModifierBlock_FreeRailModifiers",
    ),
];

// --- Tests. --------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, elf_image, fill};
    use crate::difftest::{adopt_stale, maybe_stale, store32};
    use ssx3_game_base::obj_node::ModLink;

    /// The typed words as the guest lays them out.
    const BLOCK_NODE: u32 = 0x00;
    const BLOCK_BOOST: u32 = 0x0c;

    // The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x8480;
    const MAGIC: u32 = 0x5e0a_0048;
    const STACK: u32 = crate::difftest::SP;
    // The call counter, the call index the fakes unwind at (none: all ones), the two scripted
    // mutations (address, value and call index each: the fake of that call stores the value after
    // its journal entry is written), the word the wrappers store the outcome in, and the journal:
    // one 0x40-byte slot per fake call (the implementation's address at +0, the whole `a0` at
    // +0x08 and `a1` at +0x10, the block's four owner words at +0x20 as the call saw them).
    const COUNTER: u32 = DATA + 0x1_0000;
    const UNWIND_AT: u32 = DATA + 0x1_0004;
    const MUTATIONS: u32 = DATA + 0x1_0010;
    const RESULT: u32 = DATA + 0x1_0100;
    const JOURNAL: u32 = DATA + 0x1_0400;

    // The fixtures (all 16-aligned): the block, two root nodes (v-table word at +0), two boost
    // objects (v-table word at +4), three v-tables the fixtures build, five links.
    const BLOCK: u32 = DATA + 0x2_0000;
    const NODES: [u32; 2] = [DATA + 0x2_1000, DATA + 0x2_1100];
    const BOOSTS: [u32; 2] = [DATA + 0x2_1200, DATA + 0x2_1300];
    const FIXTURE_VTS: [u32; 3] = [DATA + 0x2_2000, DATA + 0x2_2200, DATA + 0x2_2400];
    const LINKS: [u32; 5] = [
        DATA + 0x2_3000,
        DATA + 0x2_3100,
        DATA + 0x2_3200,
        DATA + 0x2_3300,
        DATA + 0x2_3400,
    ];

    // The v-tables of the closed families in `SLUS_207.72` (every entry's `this` adjustment is 0
    // there), and the implementations of each slot (see the module doc for the proof): the eight
    // root-transform v-tables (slot 1 destructor, slot 13 `setBoundBox`), the two boost
    // (physics), five particle/effect and two rail v-tables (slot 1).
    const ROOT_VTS: [u32; 8] = [
        0x0049_13f8,
        0x0048_f250,
        0x0048_f168,
        0x0048_f080,
        0x0048_f338,
        0x0048_f420,
        0x0048_f508,
        0x0048_f5f0,
    ];
    const BOOST_VTS: [u32; 2] = [0x0049_13b8, 0x0049_0898];
    const PARTICLE_VTS: [u32; 5] = [
        0x0049_1340,
        0x0049_12f8,
        0x0049_12b0,
        0x0049_1268,
        0x0049_1220,
    ];
    const RAIL_VTS: [u32; 2] = [0x0049_11d0, 0x0049_1200];
    const ROOT_DELETES: [u32; 8] = [
        0x0036_0b00,
        0x0036_1b18,
        0x0035_a250,
        0x0036_1c78,
        0x0036_1aa8,
        0x0036_19e0,
        0x0036_1988,
        0x0036_18c8,
    ];
    const SET_BOUND_BOXES: [u32; 7] = [
        0x0036_0b88,
        0x0036_1d00,
        0x0036_1bf0,
        0x0036_1b60,
        0x0036_1ae0,
        0x0036_1a30,
        0x0036_1918,
    ];
    const BOOST_DELETES: [u32; 2] = [0x0036_0c28, 0x0036_1488];
    const PARTICLE_DELETES: [u32; 5] = [
        0x0036_0c98,
        0x0034_5828,
        0x0034_5ad0,
        0x0034_5e88,
        0x0034_6228,
    ];
    const RAIL_DELETES: [u32; 2] = [0x0035_bd70, 0x0036_0d40];
    // Slot 12 of the root v-tables (`GetTransformBounds`): the fixtures' neighbouring entries, so
    // a call through the wrong slot reaches another interface's method (a different target).
    const GET_BOUND_BOXES: [u32; 7] = [
        0x0036_0b80,
        0x0036_1910,
        0x0036_1a28,
        0x0036_1ad8,
        0x0036_1b58,
        0x0036_1be0,
        0x0036_1d18,
    ];
    // The `this` adjustments the entries take, as halfwords: zero, positive, negative, and the
    // halfword's extremes.
    const ADJUSTMENTS: [u32; 8] = [0, 4, 0x10, 0xfff8, 0x7ffc, 0x8000, 0xfffc, 0x20];
    // The rail ids the links take (negative as 32-bit words too).
    const IDS: [u32; 8] = [
        0,
        1,
        5,
        7,
        0x7fff_ffff,
        0x8000_0000,
        0xffff_fff0,
        0xffff_ffff,
    ];
    // Whole registers: low word zero with the upper word set, all ones, negative words, a pointer.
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

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn get32(c: &mut Cpu, a: u32) -> u32 {
        c.bus.read32(a)
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pick64(r: &mut Rng, of: &[u64]) -> u64 {
        of[r.next_u32() as usize % of.len()]
    }

    // An argument register for the low word `v`: sign-extended, one time in four with a random
    // upper half (the bodies use the low word of a pointer argument only).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 4 {
            0 => (r.next_u32() as u64) << 32 | v as u64,
            _ => sx(v),
        }
    }

    // A whole register: an edge value, a pointer, or random.
    fn wide(r: &mut Rng) -> u64 {
        match r.next_u32() % 4 {
            0 => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
            1 => sx(BLOCK + 0x40),
            _ => pick64(r, &WIDE),
        }
    }

    // The integer argument registers `a0`.., whole 64-bit.
    fn args64(c: &mut Cpu, a: &[u64]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = *v;
        }
    }

    // --- The fake callees. -----------------------------------------------------------------------

    // One call of an implementation of a slot: journal its address, the whole `a0` and `a1` (the
    // registers every implementation reads) and the block's four owner words as the call sees
    // them (a clear that came too early or a pointer that was read late shows), then carry out
    // the scripted mutations of this call (what a destructor does to the objects around it) and
    // return, or unwind when this is the call the fixture picked.
    fn method_effect(c: &mut Cpu, tag: u64) {
        let n = get32(c, COUNTER);
        put32(c, COUNTER, n + 1);
        let slot = JOURNAL + 0x40 * (n % 32);
        let (a0, a1) = (c.g[A0][0], c.g[A1][0]);
        put64(c, slot, tag);
        put64(c, slot + 8, a0);
        put64(c, slot + 0x10, a1);
        let owners = [BLOCK_NODE, BLOCK_BOOST, BLOCK_EFFECTS, BLOCK_RAILS];
        for (i, off) in owners.into_iter().enumerate() {
            let v = c.peek_span(BLOCK + off, 4, |c| get32(c, BLOCK + off));
            put64(c, slot + 0x20 + 8 * i as u32, v as u64);
        }
        for i in 0..2 {
            let m = MUTATIONS + 12 * i;
            let (addr, val, call) = (get32(c, m), get32(c, m + 4), get32(c, m + 8));
            if addr != 0 && call == n {
                store32(c, addr, val);
            }
        }
        c.pc = if n == get32(c, UNWIND_AT) {
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $tag:literal;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    method_effect(c, $tag);
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // The implementations of the slots the bodies call (a fake at each override slot, so the
    // call goes to the real interface's address) and the slot-12 getters the neighbouring v-table
    // entries hold.
    gated_fakes! {
        fake_00360b00 s12 OVERRIDE_00360B00 f_00360b00__generated 0x0036_0b00;
        fake_00361b18 s12 OVERRIDE_00361B18 f_00361b18__generated 0x0036_1b18;
        fake_0035a250 s11 OVERRIDE_0035A250 f_0035a250__generated 0x0035_a250;
        fake_00361c78 s12 OVERRIDE_00361C78 f_00361c78__generated 0x0036_1c78;
        fake_00361aa8 s12 OVERRIDE_00361AA8 f_00361aa8__generated 0x0036_1aa8;
        fake_003619e0 s12 OVERRIDE_003619E0 f_003619e0__generated 0x0036_19e0;
        fake_00361988 s12 OVERRIDE_00361988 f_00361988__generated 0x0036_1988;
        fake_003618c8 s12 OVERRIDE_003618C8 f_003618c8__generated 0x0036_18c8;
        fake_00360b88 s12 OVERRIDE_00360B88 f_00360b88__generated 0x0036_0b88;
        fake_00361d00 s12 OVERRIDE_00361D00 f_00361d00__generated 0x0036_1d00;
        fake_00361bf0 s12 OVERRIDE_00361BF0 f_00361bf0__generated 0x0036_1bf0;
        fake_00361b60 s12 OVERRIDE_00361B60 f_00361b60__generated 0x0036_1b60;
        fake_00361ae0 s12 OVERRIDE_00361AE0 f_00361ae0__generated 0x0036_1ae0;
        fake_00361a30 s12 OVERRIDE_00361A30 f_00361a30__generated 0x0036_1a30;
        fake_00361918 s12 OVERRIDE_00361918 f_00361918__generated 0x0036_1918;
        fake_00360c28 s12 OVERRIDE_00360C28 f_00360c28__generated 0x0036_0c28;
        fake_00361488 s12 OVERRIDE_00361488 f_00361488__generated 0x0036_1488;
        fake_00360c98 s12 OVERRIDE_00360C98 f_00360c98__generated 0x0036_0c98;
        fake_00345828 s11 OVERRIDE_00345828 f_00345828__generated 0x0034_5828;
        fake_00345ad0 s11 OVERRIDE_00345AD0 f_00345ad0__generated 0x0034_5ad0;
        fake_00345e88 s11 OVERRIDE_00345E88 f_00345e88__generated 0x0034_5e88;
        fake_00346228 s11 OVERRIDE_00346228 f_00346228__generated 0x0034_6228;
        fake_0035bd70 s11 OVERRIDE_0035BD70 f_0035bd70__generated 0x0035_bd70;
        fake_00360d40 s12 OVERRIDE_00360D40 f_00360d40__generated 0x0036_0d40;
        fake_00360b80 s12 OVERRIDE_00360B80 f_00360b80__generated 0x0036_0b80;
        fake_00361910 s12 OVERRIDE_00361910 f_00361910__generated 0x0036_1910;
        fake_00361a28 s12 OVERRIDE_00361A28 f_00361a28__generated 0x0036_1a28;
        fake_00361ad8 s12 OVERRIDE_00361AD8 f_00361ad8__generated 0x0036_1ad8;
        fake_00361b58 s12 OVERRIDE_00361B58 f_00361b58__generated 0x0036_1b58;
        fake_00361be0 s12 OVERRIDE_00361BE0 f_00361be0__generated 0x0036_1be0;
        fake_00361d18 s12 OVERRIDE_00361D18 f_00361d18__generated 0x0036_1d18;
    }

    // --- The machine. ----------------------------------------------------------------------------

    // The world the bodies run in: the counters, the mutations, the journal and the stack window
    // zeroed; on one seed in seven the call numbered `(seed / 7) % calls` unwinds (`calls`: the
    // most calls the function makes; none if zero).
    fn world(c: &mut Cpu, seed: u32, calls: u32) {
        put32(c, COUNTER, 0);
        let unwind = if calls > 0 && seed % 7 == 6 {
            (seed / 7) % calls
        } else {
            !0
        };
        put32(c, UNWIND_AT, unwind);
        for off in (0..0x18).step_by(4) {
            put32(c, MUTATIONS + off, 0);
        }
        for off in (0..0x800).step_by(4) {
            put32(c, JOURNAL + off, 0);
        }
        for off in (0..0x400).step_by(4) {
            put32(c, STACK - 0x400 + off, 0);
        }
    }

    // Script mutation `i`: at fake call number `call`, store `val` at `addr`.
    fn mutation(c: &mut Cpu, i: u32, addr: u32, val: u32, call: u32) {
        let m = MUTATIONS + 12 * i;
        put32(c, m, addr);
        put32(c, m + 4, val);
        put32(c, m + 8, call);
    }

    // A scrambled machine at `entry`, the fakes armed, the game's image loaded (the v-tables of
    // the closed families), the world set up, then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        calls: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                elf_image(c);
                world(c, seed, calls);
                fix(c, &mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Store the outcome the oracle compares (it compares RAM, not registers): where the function
    // went and, once it returned, the stack and return registers.
    fn outcome(c: &mut Cpu, ra: u32) {
        let (pc, sp, ra_now) = (c.pc, c.g[SP][0], c.g[RA][0]);
        put64(c, RESULT + 8, pc as u64);
        if pc == ra {
            put64(c, RESULT + 0x10, sp);
            put64(c, RESULT + 0x18, ra_now);
        }
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                ($f)(c);
                outcome(c, ra);
            }
        };
    }

    // --- The fixtures. ---------------------------------------------------------------------------

    // The entry at `vt + off`: a random `this` adjustment (with a random padding halfword) and a
    // method.
    fn put_slot(c: &mut Cpu, r: &mut Rng, vt: u32, off: u32, methods: &[u32]) {
        let adjustment = pick(r, &ADJUSTMENTS);
        let padding = r.next_u32() << 16;
        put32(c, vt + off, adjustment | padding);
        let target = pick(r, methods);
        put32(c, vt + off + 4, target);
    }

    // The three fixture v-tables: random words, the entry at `slot` one of `methods`, and the
    // entries around it other interface's methods (slot 12 getters).
    fn put_vtables(c: &mut Cpu, r: &mut Rng, slot: u32, methods: &[u32]) {
        for vt in FIXTURE_VTS {
            fill(c, r, vt, 0x40);
            put_slot(c, r, vt, slot - 8, &GET_BOUND_BOXES);
            put_slot(c, r, vt, slot + 8, &GET_BOUND_BOXES);
            put_slot(c, r, vt, slot, methods);
        }
    }

    // A v-table for an object: one of the family's real v-tables (the game's data, adjustment 0)
    // or, two times in three, one of the fixtures'.
    fn vtable_of(r: &mut Rng, real: &[u32]) -> u32 {
        match r.next_u32() % 3 {
            0 => pick(r, real),
            _ => pick(r, &FIXTURE_VTS),
        }
    }

    fn put_node(c: &mut Cpu, r: &mut Rng, node: u32, vt: u32) {
        fill(c, r, node, 0x10);
        put32(c, node + NODE_VTABLE, vt);
    }

    fn put_boost(c: &mut Cpu, r: &mut Rng, boost: u32, vt: u32) {
        fill(c, r, boost, 0x10);
        put32(c, boost + BOOST_VTABLE, vt);
    }

    fn put_link(c: &mut Cpu, r: &mut Rng, link: u32, next: u32, vt: u32, id: u32) {
        fill(c, r, link, 0x10);
        put32(c, link + LINK_NEXT, next);
        put32(c, link + LINK_VTABLE, vt);
        put32(c, link + RAIL_LINK_ID, id);
    }

    // A chain of `len` links (the first `len` of `LINKS` from `rot` on), each with a v-table of
    // the family and a rail id.
    fn chain(c: &mut Cpu, r: &mut Rng, len: usize, rot: usize, real: &[u32]) -> Vec<u32> {
        let order: Vec<u32> = (0..len).map(|k| LINKS[(k + rot) % LINKS.len()]).collect();
        for (k, &link) in order.iter().enumerate() {
            let next = order.get(k + 1).copied().unwrap_or(0);
            let vt = vtable_of(r, real);
            let id = pick(r, &IDS);
            put_link(c, r, link, next, vt, id);
        }
        order
    }

    // Up to two scripted changes a destructor makes at its call (the call `k` deletes the link
    // `order[k]`): cut the list after the link (its `next` was read before the call), point it at
    // another link, change the v-table of the next link or its `next` (both read when that link
    // is visited, after this call), or clear the block's list word (read once, at the start).
    // None of them makes the walk loop.
    fn list_mutations(c: &mut Cpu, r: &mut Rng, order: &[u32], head_off: u32, real: &[u32]) {
        let len = order.len();
        if len == 0 {
            return;
        }
        for i in 0..2 {
            let k = r.next_u32() as usize % len;
            let (addr, val) = match r.next_u32() % 6 {
                1 => (order[k] + LINK_NEXT, 0),
                2 => (order[k] + LINK_NEXT, order[(k + 2) % len]),
                3 if k + 1 < len => (order[k + 1] + LINK_VTABLE, vtable_of(r, real)),
                4 => (BLOCK + head_off, 0),
                5 if k + 1 < len => {
                    let skip = if k + 1 < len - 1 { order[len - 1] } else { 0 };
                    (order[k + 1] + LINK_NEXT, skip)
                }
                _ => continue,
            };
            mutation(c, i, addr, val, k as u32);
        }
    }

    // On half of the seeds the list head at `head_off` and every link of the chain are typed
    // (`ModLink`), after all the raw writes (the scripted mutations store through `store32`).
    fn maybe_typed_links(c: &mut Cpu, r: &mut Rng, head_off: u32, order: &[u32]) {
        if r.next_u32() % 2 == 0 {
            adopt_stale::<ModLink>(c, BLOCK + head_off);
            for &link in order {
                adopt_stale::<ModLink>(c, link);
            }
        }
    }

    // The block with a chain of zero to five links at the list word `head_off`: the family's
    // v-tables built, the block's other words random.
    fn list_fixture(
        c: &mut Cpu,
        r: &mut Rng,
        head_off: u32,
        real: &[u32],
        methods: &[u32],
    ) -> Vec<u32> {
        fill(c, r, BLOCK, 0x10);
        put_vtables(c, r, VT_DELETE, methods);
        let len = r.next_u32() as usize % 6;
        let rot = r.next_u32() as usize % LINKS.len();
        let order = chain(c, r, len, rot, real);
        put32(c, BLOCK + head_off, order.first().copied().unwrap_or(0));
        list_mutations(c, r, &order, head_off, real);
        order
    }

    // --- ModifierBlock_SetTransformBounds. -------------------------------------------------------

    wrapped!(
        old_set_transform_bounds,
        ssx3_ee::s11::f_00352bc0__generated
    );
    wrapped!(
        typed_set_transform_bounds,
        a_modifier_block_set_transform_bounds
    );

    // Branches: the block's node null (one seed in eight: no call) or one of two nodes, whose
    // v-table is one of the eight root v-tables of the game (the slot's real implementation, the
    // adjustment 0) or a fixture v-table (the entry at slot 13 one of the seven `setBoundBox`
    // implementations at one of eight `this` adjustments: zero, positive, negative, the
    // halfword's extremes, with a random padding halfword; the entries at slots 12 and 14 other
    // interface's getters, so a call through a neighbouring slot has another target); `a1` a whole
    // register (edge values, a pointer, a random upper half) handed on whole to the method and
    // journaled with `a0` (the node plus the adjustment, sign-extended); `a0` a block pointer with
    // a random upper half on one seed in four (the low word is used); the call unwinding on one
    // seed in seven. Not reached: a destructor-less path (this function only reads and forwards).
    #[test]
    fn modifier_block_set_transform_bounds_boundary() {
        run(
            old_set_transform_bounds,
            typed_set_transform_bounds,
            0x0035_2bc0,
            300,
            1,
            &|c, r| {
                fill(c, r, BLOCK, 0x10);
                put_vtables(c, r, VT_SET_BOUND_BOX, &SET_BOUND_BOXES);
                for node in NODES {
                    let vt = vtable_of(r, &ROOT_VTS);
                    put_node(c, r, node, vt);
                }
                let node = match r.next_u32() % 8 {
                    0 => 0,
                    k => NODES[(k % 2) as usize],
                };
                put32(c, BLOCK + BLOCK_NODE, node);
                let bound_box = wide(r);
                let block = junk(r, BLOCK);
                args64(c, &[block, bound_box]);
                maybe_stale::<ModifierBlock>(c, r, BLOCK);
            },
        );
    }

    // --- ModifierBlock_FreeTransform. ------------------------------------------------------------

    wrapped!(old_free_transform, ssx3_ee::s11::f_003530d0__generated);
    wrapped!(typed_free_transform, a_modifier_block_free_transform);

    // Branches: the node null (nothing called, nothing stored) or a root node with a root v-table
    // of the game or a fixture v-table (slot 1 one of the eight root destructors, the eight
    // adjustments, slots 0 and 2 other interface's methods); the destructor called with
    // `a1 = 3` (journaled with the adjusted `a0`), the block's owner words as the call sees them
    // (the node still there: the clear comes after the call); then the block's node word cleared
    // whatever the destructor left in it: the destructor (a scripted mutation, three seeds in
    // four) swaps the other node in, clears it or changes the boost word, which stays as the
    // destructor left it; a callee that unwinds (one seed in seven) leaves the node word as it
    // is. `a0` a block pointer with a random upper half on one seed in four.
    #[test]
    fn modifier_block_free_transform_boundary() {
        run(
            old_free_transform,
            typed_free_transform,
            0x0035_30d0,
            300,
            1,
            &|c, r| {
                fill(c, r, BLOCK, 0x10);
                put_vtables(c, r, VT_DELETE, &ROOT_DELETES);
                for node in NODES {
                    let vt = vtable_of(r, &ROOT_VTS);
                    put_node(c, r, node, vt);
                }
                let node = match r.next_u32() % 8 {
                    0 => 0,
                    k => NODES[(k % 2) as usize],
                };
                put32(c, BLOCK + BLOCK_NODE, node);
                match r.next_u32() % 4 {
                    1 => mutation(c, 0, BLOCK + BLOCK_NODE, NODES[1], 0),
                    2 => mutation(c, 0, BLOCK + BLOCK_NODE, 0, 0),
                    3 => mutation(c, 0, BLOCK + BLOCK_BOOST, NODES[0], 0),
                    _ => {}
                }
                let block = junk(r, BLOCK);
                args64(c, &[block]);
                maybe_stale::<ModifierBlock>(c, r, BLOCK);
            },
        );
    }

    // --- ModifierBlock_FreeBoost. ----------------------------------------------------------------

    wrapped!(old_free_boost, ssx3_ee::s11::f_00353188__generated);
    wrapped!(typed_free_boost, a_modifier_block_free_boost);

    // Branches: the boost null (nothing called, nothing stored) or one of two boost objects whose
    // v-table word at +4 is one of the two physics v-tables of the game or a fixture v-table
    // (slot 1 one of the two physics destructors, the eight adjustments, slots 0 and 2 other
    // interface's methods); the destructor called with `a1 = 3`; the boost word cleared after it
    // whatever the destructor left there (a scripted mutation swaps the other boost in, clears it
    // or changes the node word, which stays); the unwinding callee leaves the word as it is.
    #[test]
    fn modifier_block_free_boost_boundary() {
        run(
            old_free_boost,
            typed_free_boost,
            0x0035_3188,
            300,
            1,
            &|c, r| {
                fill(c, r, BLOCK, 0x10);
                put_vtables(c, r, VT_DELETE, &BOOST_DELETES);
                for boost in BOOSTS {
                    let vt = vtable_of(r, &BOOST_VTS);
                    put_boost(c, r, boost, vt);
                }
                let boost = match r.next_u32() % 8 {
                    0 => 0,
                    k => BOOSTS[(k % 2) as usize],
                };
                put32(c, BLOCK + BLOCK_BOOST, boost);
                match r.next_u32() % 4 {
                    1 => mutation(c, 0, BLOCK + BLOCK_BOOST, BOOSTS[1], 0),
                    2 => mutation(c, 0, BLOCK + BLOCK_BOOST, 0, 0),
                    3 => mutation(c, 0, BLOCK + BLOCK_NODE, BOOSTS[0], 0),
                    _ => {}
                }
                let block = junk(r, BLOCK);
                args64(c, &[block]);
                maybe_stale::<ModifierBlock>(c, r, BLOCK);
            },
        );
    }

    // --- ModifierBlock_FreeParticles. ------------------------------------------------------------

    wrapped!(old_free_particles, ssx3_ee::s11::f_003531d0__generated);
    wrapped!(typed_free_particles, a_modifier_block_free_particles);

    // Branches: the list empty (the head null: no call) or one to five links (the five `LINKS`,
    // rotated), each with a v-table word at +8: one of the five particle/effect v-tables of the
    // game or a fixture v-table (slot 1 one of the five particle/effect destructors, the eight
    // adjustments, slots 0 and 2 other interface's methods); every link destructed once, in list
    // order, with `a1 = 3` and the adjusted `a0` (journaled with the block's owner words). Two
    // scripted mutations at random calls (a destructor's effect on the objects around it): the
    // link's own `next` cut or rewired (the walk goes on with the `next` read before the call),
    // the next link's v-table or `next` changed (read when that link is visited, after the call),
    // the block's list word cleared (read once). One seed in seven unwinds at one of the calls
    // (the walk stops). `a0` a block pointer with a random upper half on one seed in four.
    #[test]
    fn modifier_block_free_particles_boundary() {
        run(
            old_free_particles,
            typed_free_particles,
            0x0035_31d0,
            600,
            5,
            &|c, r| {
                let order = list_fixture(c, r, BLOCK_EFFECTS, &PARTICLE_VTS, &PARTICLE_DELETES);
                let block = junk(r, BLOCK);
                args64(c, &[block]);
                maybe_typed_links(c, r, BLOCK_EFFECTS, &order);
            },
        );
    }

    // --- ModifierBlock_FreeRailModifiers. --------------------------------------------------------

    wrapped!(old_free_rail_modifiers, ssx3_ee::s11::f_00353300__generated);
    wrapped!(
        typed_free_rail_modifiers,
        a_modifier_block_free_rail_modifiers
    );

    // The id argument: every rail modifier (all ones), the id word of a chain link sign-extended
    // (as the compiled callers pass it: the first link with that id is the match, duplicates
    // exist), the same word zero-extended (a negative link id then matches nothing, as the
    // whole-register compare says), 32-bit `-1` zero-extended (not "every": no match either), or
    // a whole random register.
    fn rail_id(c: &mut Cpu, r: &mut Rng, order: &[u32]) -> u64 {
        let link_id = |c: &mut Cpu, r: &mut Rng| {
            if order.is_empty() {
                0
            } else {
                let link = order[r.next_u32() as usize % order.len()];
                get32(c, link + RAIL_LINK_ID)
            }
        };
        match r.next_u32() % 8 {
            0 | 1 => !0,
            2..=4 => sx(link_id(c, r)),
            5 => link_id(c, r) as u64,
            6 => 0xffff_ffff,
            _ => wide(r),
        }
    }

    // Branches: the list empty (the head null: no call, whatever the id); `id` all ones (the
    // free-all walk: as `FreeParticles`, link by link, `next` read before the call, v-table
    // after the earlier calls); a matching id (the first link whose id equals it is destructed
    // with `a1 = 3`, nothing else is called, and nothing after it is read: the other links are
    // untouched); no match (the whole list walked, no call: the id compare is over the whole
    // register: zero-extended negative ids and 32-bit `-1` never match a sign-extended link id);
    // the v-tables (the two rail v-tables of the game or a fixture v-table with slot 1 one of the
    // two rail destructors at the eight adjustments), the scripted destructor effects and the
    // unwinding callee (one seed in seven) as in `FreeParticles`. `a0` a block pointer with a
    // random upper half on one seed in four.
    #[test]
    fn modifier_block_free_rail_modifiers_boundary() {
        run(
            old_free_rail_modifiers,
            typed_free_rail_modifiers,
            0x0035_3300,
            600,
            5,
            &|c, r| {
                let order = list_fixture(c, r, BLOCK_RAILS, &RAIL_VTS, &RAIL_DELETES);
                let id = rail_id(c, r, &order);
                let block = junk(r, BLOCK);
                args64(c, &[block, id]);
                maybe_typed_links(c, r, BLOCK_RAILS, &order);
            },
        );
    }
}
