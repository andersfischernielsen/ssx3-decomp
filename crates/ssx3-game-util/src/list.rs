//! `src/util/list.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-util-list-1`): the UI list (`UIList`, a circular doubly linked list with an embedded
//! sentinel) and its node dispatchers.
//!
//! The list stays in guest RAM where the register-level UI code reads it, through named offsets:
//! the first word (`+0x0`) and the head link (`+0x4`), the vtable-ish words (`+0x8`, `+0x14`,
//! `+0x18`), the tail link (`+0xc`) and the sentinel's second link (`+0x10`). A node has its
//! `prev` at `+0x0`, its `next` at `+0x4` and its interface vtable pointer at `+0x8`; a node
//! whose `next` is itself ends the walk.
//!
//! Calls into code that is still register-level stay `gcall`/`gvcall`s by address (`UIList_First`,
//! `UIListNode_IsSentinel`, `UIList_Reset`, the node methods behind the vtables), also those of
//! this unit that have an override of their own, so the call logs match the old bodies'.
//!
//! Not reproduced on purpose: cycle charges, event delivery on the loops' back edges, the stack
//! frames and the scratch values the old bodies left in registers.

use crate::abi::{arg, ret, set_ret};
use crate::call::{Flow, JOB_RA, Unwound, call_ptr, gcall, gvcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `UIList_First(list)`: the first node, or null for an empty list.
const LIST_FIRST: u32 = 0x0039_7840;
/// `UIList_Reset(list)`.
const LIST_RESET: u32 = 0x0039_7930;

// --- Guest data. -------------------------------------------------------------------------------

// A list (`UIList`).
const L_SELF: u32 = 0x0;
const L_HEAD: u32 = 0x4;
const L_VT_B: u32 = 0x8;
const L_TAIL: u32 = 0xc;
const L_SENTINEL_LINK: u32 = 0x10;
const L_VT_A: u32 = 0x14;
const L_VT_C: u32 = 0x18;
/// The embedded sentinel node the empty list points at.
const L_SENTINEL: u32 = 0xc;

// A node (`UIObject`).
const N_PREV: u32 = 0x0;
const N_NEXT: u32 = 0x4;
const N_VTABLE: u32 = 0x8;

/// The vtables the constructor installs (the second one twice).
const LIST_VTABLE_A: u32 = 0x0049_4cc0;
const LIST_VTABLE_C: u32 = 0x0049_4c98;

/// Slot 2 of an object's vtable (`+0x10`): the method `UIListNode_Accept` and `_v03` forward to.
const NODE_FORWARD_SLOT: u32 = 2;
/// Slot 1 of a node's vtable (`+0x8`): the destroying method `UIList_DeleteAll` calls (flag 3).
const NODE_DELETE_SLOT: u32 = 1;
/// Slot 3 of a node's vtable (`+0x18`): the visitor `UIList_v03` runs.
const NODE_VISIT_SLOT: u32 = 3;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

// --- The list. ---------------------------------------------------------------------------------

/// `UIObject* UIList_Last(UIList* list)` (0x397858): the last node, or null for an empty list
/// (the tail's `prev` is the tail itself).
pub fn last(c: &mut Cpu, list: u32) -> u32 {
    let tail = rd32(c, list + L_TAIL);
    let first = rd32(c, tail + N_PREV);
    if first == tail { 0 } else { tail }
}

/// `void UIList_PushFront(UIList* list, UIObject* item)` (0x3978f0): link `item` in at the head.
pub fn push_front(c: &mut Cpu, list: u32, item: u32) {
    let head = rd32(c, list + L_HEAD);
    wr32(c, item + N_NEXT, head);
    let before = rd32(c, head + N_PREV);
    wr32(c, item + N_PREV, before);
    wr32(c, head + N_PREV, item);
    wr32(c, list + L_HEAD, item);
}

/// `void UIList_PushBack(UIList* list, UIObject* item)` (0x397910): link `item` in at the tail.
pub fn push_back(c: &mut Cpu, list: u32, item: u32) {
    let tail = rd32(c, list + L_TAIL);
    wr32(c, item + N_PREV, tail);
    let after = rd32(c, tail + N_NEXT);
    wr32(c, item + N_NEXT, after);
    wr32(c, tail + N_NEXT, item);
    wr32(c, list + L_TAIL, item);
}

/// `void UIList_Reset(UIList* list)` (0x397930): make the list empty (head and tail point at
/// the embedded sentinel).
pub fn reset(c: &mut Cpu, list: u32) {
    let sentinel = list.wrapping_add(L_SENTINEL);
    wr32(c, list + L_SELF, list);
    wr32(c, list + L_SENTINEL_LINK, sentinel);
    wr32(c, list + L_HEAD, sentinel);
    wr32(c, list + L_TAIL, list);
}

/// `UIList* UIList_ctor(UIList* self)` (0x3977e8): an empty circular list with its vtables; `self`.
pub fn ctor(c: &mut Cpu, this: u32) -> R<u32> {
    let sentinel = this.wrapping_add(L_SENTINEL);
    wr32(c, this + L_HEAD, this);
    wr32(c, this + L_SELF, this);
    wr32(c, this + L_VT_C, LIST_VTABLE_C);
    wr32(c, this + L_VT_A, LIST_VTABLE_A);
    wr32(c, this + L_TAIL, sentinel);
    wr32(c, this + L_VT_B, LIST_VTABLE_A);
    wr32(c, this + L_SENTINEL_LINK, sentinel);
    gcall(c, LIST_RESET, [this, sentinel])?;
    Ok(this)
}

/// `int UIList_Count(UIList* list)` (0x3979c0): the number of steps from the head to the node
/// whose `next` is itself.
pub fn count(c: &mut Cpu, list: u32) -> u32 {
    let mut node = rd32(c, list + L_HEAD);
    let mut n = 0u32;
    loop {
        let next = rd32(c, node + N_NEXT);
        if next == node {
            return n;
        }
        node = next;
        n = n.wrapping_add(1);
    }
}

/// `UIObject* UIList_GetAt(UIList* list, int index)` (0x397870): the node `index` steps from
/// the first one (0 = first), or null past the end (a sentinel) or in an empty list.
pub fn get_at(c: &mut Cpu, list: u32, index: u32) -> R<u32> {
    let mut node = gcall(c, LIST_FIRST, [list, index])?;
    let mut left = index as i32;
    while left > 0 {
        if node == 0 {
            return Ok(0);
        }
        if crate::list_node::call_is_sentinel(c, node)? != 0 {
            break;
        }
        node = rd32(c, node + N_NEXT);
        left -= 1;
    }
    if node == 0 {
        return Ok(0);
    }
    Ok(if crate::list_node::call_is_sentinel(c, node)? == 0 {
        node
    } else {
        0
    })
}

/// `void UIList_DeleteAll(UIList* list)` (0x397948): destroy every node from the head up to
/// (not including) the node whose `next` is itself, through its vtable (flag 3), then reset
/// the list. A null link skips the call.
pub fn delete_all(c: &mut Cpu, list: u32) -> R<()> {
    let mut node = rd32(c, list + L_HEAD);
    if rd32(c, node + N_NEXT) != node {
        loop {
            let next = rd32(c, node + N_NEXT);
            if node != 0 {
                // `a2` still holds the node.
                gvcall(c, node, N_VTABLE, NODE_DELETE_SLOT, &[3, node])?;
            }
            node = next;
            if rd32(c, node + N_NEXT) == node {
                break;
            }
        }
    }
    call_reset(c, list)?;
    Ok(())
}

/// `int UIList_v03(UIList* list, void* arg)` (0x397a68): the same walk, running each node's
/// visitor (vtable slot 3) with `arg`; the first non-zero answer, else 0.
pub fn visit_all(c: &mut Cpu, list: u32, argument: u32) -> R<u32> {
    let mut node = rd32(c, list + L_HEAD);
    if rd32(c, node + N_NEXT) == node {
        return Ok(0);
    }
    loop {
        let next = rd32(c, node + N_NEXT);
        // `a2` still holds the node.
        let r = gvcall(c, node, N_VTABLE, NODE_VISIT_SLOT, &[argument, node])?;
        if r != 0 {
            return Ok(r);
        }
        node = next;
        if rd32(c, node + N_NEXT) == node {
            return Ok(0);
        }
    }
}

/// `UIListNode_Accept(UIObject* self, UIObject* node)` (0x397788) and `UIListNode_v03`
/// (0x3977b8, the same body): `node->vtable[2](node, self)`. The original moves `self` and
/// `node` on whole (`a1`, `a2` are the caller's full registers) and leaves `a3`, `t0..t3` and the
/// float registers as they are; the callee's `v0` is the answer, untouched.
pub fn node_forward(c: &mut Cpu, this: u64, node: u64) -> Flow {
    let table = c.lw(node as u32) as u32;
    let at = table.wrapping_add(NODE_FORWARD_SLOT * 8);
    let delta = c.lh(at) as u32;
    let target = c.lw(at.wrapping_add(4)) as u32;
    c.g[A0][0] = sx((node as u32).wrapping_add(delta));
    c.g[A1][0] = this;
    c.g[A2][0] = node;
    call_ptr(c, target, JOB_RA)
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: its result and the caller's return address back (nothing
/// if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`], for a function with no result (`v0` is not touched).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_last(c: &mut Cpu) {
    let r = last(c, arg(c, 0));
    set_ret(c, r);
    ret(c);
}

fn a_push_front(c: &mut Cpu) {
    push_front(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_push_back(c: &mut Cpu) {
    push_back(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_reset(c: &mut Cpu) {
    reset(c, arg(c, 0));
    ret(c);
}

fn a_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ctor(c, arg(c, 0));
    done(c, ra, r);
}

fn a_count(c: &mut Cpu) {
    let r = count(c, arg(c, 0));
    set_ret(c, r);
    ret(c);
}

fn a_get_at(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = get_at(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_delete_all(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = delete_all(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_visit_all(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = visit_all(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_node_forward(c: &mut Cpu) {
    let (this, node, ra) = (c.g[A0][0], c.g[A1][0], c.g[RA][0]);
    if node_forward(c, this, node).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// UIList_Reset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_reset(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00397930;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_reset)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        reset(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0039_7788, a_node_forward, "UIListNode_Accept"),
    (0x0039_77b8, a_node_forward, "UIListNode_v03"),
    (0x0039_77e8, a_ctor, "UIList_ctor"),
    (0x0039_7858, a_last, "UIList_Last"),
    (0x0039_7870, a_get_at, "UIList_GetAt"),
    (0x0039_78f0, a_push_front, "UIList_PushFront"),
    (0x0039_7910, a_push_back, "UIList_PushBack"),
    (0x0039_7930, a_reset, "UIList_Reset"),
    (0x0039_7948, a_delete_all, "UIList_DeleteAll"),
    (0x0039_79c0, a_count, "UIList_Count"),
    (0x0039_7a68, a_visit_all, "UIList_v03"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE};
    use crate::difftest::{DATA, Rng};

    const SEEDS: u32 = 200;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x6000;
    /// The list, its nodes, the node vtable and the visitor's argument string.
    const LIST: u32 = DATA + 0x100;
    const NODES: u32 = DATA + 0x400;
    const VT: u32 = DATA + 0x2000;
    const STR: u32 = DATA + 0x1800;
    const NODE_STEP: u32 = 0x100;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = ssx3_ee_rt::cpu::sx(*v);
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x3900_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The address of node `i` of the fixture chains.
    fn node(i: u32) -> u32 {
        NODES + i * NODE_STEP
    }

    /// The tail is a node whose `prev` is itself (an empty list), or another node.
    #[test]
    fn last_boundary() {
        store_v0!(t, a_last);
        run(t, 0x0039_7858, SEEDS, &|c, r, seed| {
            let tail = [node(0), node(0), node(2), node(1)][(seed % 4) as usize];
            put32(c, LIST + L_TAIL, tail);
            put32(
                c,
                node(0) + N_PREV,
                if seed % 3 == 0 { node(0) } else { r.next_u32() },
            );
            put32(
                c,
                node(1) + N_PREV,
                if seed % 5 == 0 { node(1) } else { r.next_u32() },
            );
            args(c, &[LIST]);
        });
    }

    /// A list with a head node (any `prev`) and a fresh item with garbage links.
    fn link_fixture(c: &mut Cpu, r: &mut Rng, head_off: u32) {
        put32(c, LIST + head_off, node(0));
        put32(c, node(0), r.next_u32());
        put32(c, node(0) + N_NEXT, r.next_u32());
        put32(c, node(1), r.next_u32());
        put32(c, node(1) + N_NEXT, r.next_u32());
        args(c, &[LIST, node(1)]);
    }

    #[test]
    fn push_front_boundary() {
        run(a_push_front, 0x0039_78f0, SEEDS, &|c, r, _| {
            link_fixture(c, r, L_HEAD)
        });
    }

    #[test]
    fn push_back_boundary() {
        run(a_push_back, 0x0039_7910, SEEDS, &|c, r, _| {
            link_fixture(c, r, L_TAIL)
        });
    }

    /// Every list word garbage; the five words are overwritten or left as they were.
    #[test]
    fn reset_boundary() {
        run(a_reset, 0x0039_7930, SEEDS, &|c, r, _| {
            for k in 0..7 {
                put32(c, LIST + 4 * k, r.next_u32());
            }
            args(c, &[LIST]);
        });
    }

    /// The constructor on dirty memory; the real `UIList_Reset` runs on both sides.
    #[test]
    fn ctor_boundary() {
        store_v0!(t, a_ctor);
        run(t, 0x0039_77e8, SEEDS, &|c, r, _| {
            for k in 0..10 {
                put32(c, LIST + 4 * k, r.next_u32());
            }
            args(c, &[LIST]);
        });
    }

    /// A chain of 0..4 steps to the self-linked terminator, and a looser one that ends at once.
    #[test]
    fn count_boundary() {
        store_v0!(t, a_count);
        run(t, 0x0039_79c0, SEEDS, &|c, _, seed| {
            put32(c, LIST + L_HEAD, node(0));
            let n = seed % 5;
            for i in 0..5u32 {
                let next = if i + 1 <= n { node(i + 1) } else { node(i) };
                put32(c, node(i) + N_NEXT, next);
            }
            args(c, &[LIST]);
        });
    }

    /// Empty list, a three-node chain ending in a terminator, and a chain ending in a null link;
    /// indices -1, 0 to 4 (the first, a later one, the terminator, past it).
    #[test]
    fn get_at_boundary() {
        store_v0!(t, a_get_at);
        run(t, 0x0039_7870, SEEDS, &|c, _, seed| {
            let term = node(3);
            put32(c, LIST + L_HEAD, if seed % 3 == 0 { term } else { node(0) });
            put32(c, term + N_NEXT, term);
            put32(c, node(0) + N_NEXT, node(1));
            put32(c, node(1) + N_NEXT, if seed % 3 == 2 { 0 } else { term });
            let index = [0u32, 1, 2, 3, 4, 0xffff_ffff][((seed / 3) % 6) as usize];
            args(c, &[LIST, index]);
        });
    }

    /// An empty list (the head is the terminator), one to three nodes before the terminator; the
    /// destructor slot is a fake with a delta.
    #[test]
    fn delete_all_boundary() {
        run(a_delete_all, 0x0039_7948, SEEDS, &|c, r, seed| {
            let real = seed % 4;
            let delta = [0u32, 0x10, 0x20, 0xfff0][(seed / 4 % 4) as usize];
            put32(c, VT + 8, delta & 0xffff);
            put32(c, VT + 12, FAKE);
            for i in 0..4u32 {
                let next = if i == real { node(i) } else { node(i + 1) };
                put32(c, node(i) + N_NEXT, next);
                put32(c, node(i) + N_VTABLE, VT);
                put32(c, node(i), r.next_u32());
            }
            put32(c, LIST + L_HEAD, node(0));
            args(c, &[LIST]);
        });
    }

    /// Three nodes whose visitor (`strcasecmp(node + 0x20, arg)` or a fake) answers zero for all
    /// of them (nothing visited), or non-zero for the first, a later one; the fake always
    /// answers non-zero. A one-node list (the head is the terminator) visits nothing.
    #[test]
    fn visit_all_boundary() {
        store_v0!(t, a_visit_all);
        run(t, 0x0039_7a68, SEEDS, &|c, _, seed| {
            let real = seed % 2 == 0;
            put32(c, VT + 0x18, if real { 0x20 } else { 0 });
            put32(c, VT + 0x1c, if real { 0x0041_aa88 } else { FAKE });
            let different = (seed / 2) % 4;
            let n = 1 + (seed / 8) % 3;
            for i in 0..4u32 {
                let next = if i + 1 >= n { node(i) } else { node(i + 1) };
                put32(c, node(i) + N_NEXT, next);
                put32(c, node(i) + N_VTABLE, VT);
                put32(c, node(i) + 0x20, if i == different { 0x78 } else { 0 });
            }
            put32(c, STR, 0);
            put32(c, LIST + L_HEAD, node(0));
            args(c, &[LIST, STR]);
        });
    }

    /// The vtable of the node has the forwarded method in slot 2: a fake with a delta.
    fn forward_fixture(c: &mut Cpu, r: &mut Rng) {
        let vt = fakes::vtable(c, r, &[0x10]);
        let obj = DATA + 0x800;
        c.bus.write32(obj, vt);
        let this = DATA + 0x400;
        let a3 = r.next_u32();
        args(c, &[this, obj, 0, a3]);
        // Whole registers: the original moves a0/a1 on and leaves a3 as it is, upper halves too.
        for reg in [A0, A1, A3] {
            c.g[reg][0] = (c.g[reg][0] & 0xffff_ffff) | (u64::from(r.next_u32()) << 32);
        }
    }

    #[test]
    fn node_accept_boundary() {
        store_v0!(t, a_node_forward);
        run(t, 0x0039_7788, SEEDS, &|c, r, _| forward_fixture(c, r));
    }

    #[test]
    fn node_v03_boundary() {
        store_v0!(t, a_node_forward);
        run(t, 0x0039_77b8, SEEDS, &|c, r, _| forward_fixture(c, r));
    }
}
