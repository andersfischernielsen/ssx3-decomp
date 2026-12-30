//! `worldtriggermanager_8` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-worldtriggermanager-8`): the
//! world-sound subtree collector and the world-sound static constructor.
//!
//! The node and list structures stay in guest RAM at their addresses and layout because the
//! world/sound code is still register-level; fields are accessed through the named offsets
//! below. `cWorldSound_CollectSubtree` recurses by address through `gcall`, so the recursive
//! entries match the generated body's call log; the item-list loop keeps the generated body's
//! back-edge event check (`0x2bae00`) and cached item kind across an event. `cWorldSound_GlobalCtors`
//! calls `cWorldSound_StaticInit` at `0x2b8818` by address with `(1, 0xffff)`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, and the stale
//! argument lanes for callees that do not read them. Kernel services: none.

use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

// --- Guest data and offsets. -------------------------------------------------------------------

/// `cWorldSound` node: eight child pointers at `+0x0`..`+0x1c`, item-list head at `+0x28`.
const NODE_CHILDREN: u32 = 0x0;
const NODE_CHILDREN_COUNT: u32 = 8;
const NODE_ITEM_LIST: u32 = 0x28;

/// An item in a node's list: next pointer at `+0`, kind word at `+8`.
const ITEM_NEXT: u32 = 0x0;
const ITEM_KIND: u32 = 0x8;
const ITEM_KIND_WORLD_SOUND: u32 = 5;

/// Output list: count at `+0`, item pointers from `+4`.
const LIST_COUNT: u32 = 0x0;
const LIST_ITEMS: u32 = 0x4;

/// Loop back-edge event head of `cWorldSound_CollectSubtree`.
const COLLECT_EVENT_HEAD: u32 = 0x002b_ae00;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- World sound. ------------------------------------------------------------------------------

/// `void cWorldSound_CollectSubtree(Node* node, List** out)` (0x002badd0): append every kind-5
/// item of `node`'s item list (at `+0x28`) to `*out`, then recurse into the eight children (at
/// `+0x0`..`+0x1c`), in order, with the same output list.
pub fn world_sound_collect_subtree(c: &mut Cpu, node: u32, out: u32) -> R<()> {
    let mut item = rd32(c, node.wrapping_add(NODE_ITEM_LIST));
    if item != 0 {
        let mut kind = rd32(c, item.wrapping_add(ITEM_KIND));
        loop {
            if kind != ITEM_KIND_WORLD_SOUND {
                item = rd32(c, item.wrapping_add(ITEM_NEXT));
            } else {
                let list = rd32(c, out);
                let count = rd32(c, list.wrapping_add(LIST_COUNT));
                wr32(
                    c,
                    list.wrapping_add(LIST_ITEMS)
                        .wrapping_add(count.wrapping_shl(2)),
                    item,
                );
                wr32(c, list.wrapping_add(LIST_COUNT), count.wrapping_add(1));
                item = rd32(c, item.wrapping_add(ITEM_NEXT));
            }
            if item == 0 {
                break;
            }
            kind = rd32(c, item.wrapping_add(ITEM_KIND));
            if event_due(c) {
                deliver_event_here(c, COLLECT_EVENT_HEAD);
            }
        }
    }
    let mut child = rd32(c, node.wrapping_add(NODE_CHILDREN));
    let mut k: u32 = 0;
    loop {
        if child != 0 {
            call_world_sound_collect_subtree(c, child, out)?;
        }
        k = k.wrapping_add(1);
        if k >= NODE_CHILDREN_COUNT {
            break;
        }
        child = rd32(
            c,
            node.wrapping_add(NODE_CHILDREN)
                .wrapping_add(k.wrapping_shl(2)),
        );
    }
    Ok(())
}

/// `void cWorldSound_GlobalCtors()` (0x002baee8): the world-sound static constructor, which calls
/// `cWorldSound_StaticInit(1, 0xffff)`.
pub fn cworld_sound_global_ctors(c: &mut Cpu) -> R<()> {
    crate::worldtriggermanager_7::call_cworldsound_static_init(c, 1, 0xffff)?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_world_sound_collect_subtree(c: &mut Cpu) {
    adapt(c, e_world_sound_collect_subtree)
}

fn e_world_sound_collect_subtree(c: &mut Cpu, a: &Args) -> Done {
    world_sound_collect_subtree(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_cworld_sound_global_ctors(c: &mut Cpu) {
    adapt(c, e_cworld_sound_global_ctors)
}

fn e_cworld_sound_global_ctors(c: &mut Cpu, _: &Args) -> Done {
    cworld_sound_global_ctors(c)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// cWorldSound_CollectSubtree called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_sound_collect_subtree(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002badd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_sound_collect_subtree)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let r = world_sound_collect_subtree(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002b_add0,
        a_world_sound_collect_subtree,
        "cWorldSound_CollectSubtree",
    ),
    (
        0x002b_aee8,
        a_cworld_sound_global_ctors,
        "cWorldSound_GlobalCtors",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x2650;
    const MAGIC: u32 = 0x5e20_0056;

    const NODES: u32 = DATA + 0x1_0000;
    const ITEMS: u32 = DATA + 0x2_0000;
    const LIST: u32 = DATA + 0x3_0000;
    const OUT: u32 = DATA + 0x3_8000;

    const NODE_SIZE: u32 = 0x40;
    const ITEM_SIZE: u32 = 0x10;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Gated fake for `cWorldSound_StaticInit` (0x2b8818): records nothing, answers zero in v0,
    /// and falls back to the generated body while the gate is off.
    fn fake_static_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = sx(0);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x002b_8818, fake_static_init);
        });
        c.bus.write32(GATE, MAGIC);
    }

    /// Forward-only tree of 1..5 nodes (children have higher indices), each with 0..4 items of
    /// mixed kinds (5 and non-5), an output cell at OUT and a list with an initial count.
    fn collect_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let count = 1 + seed % 5;
        for i in 0..count {
            let node = NODES + i * NODE_SIZE;
            for k in 0..8u32 {
                let child = if i + 1 < count && (seed + i * 5 + k) % 3 == 0 {
                    let rest = count - i - 1;
                    NODES + (i + 1 + (r.next_u32() % rest)) * NODE_SIZE
                } else {
                    0
                };
                put32(c, node + 4 * k, child);
            }
            let items = (seed + i) % 5;
            let mut head = 0u32;
            for k in (0..items).rev() {
                let item = ITEMS + (i * 4 + k) * ITEM_SIZE;
                let kind = [5u32, 5, 2, 1][((seed + i + k) % 4) as usize];
                put32(c, item, head);
                put32(c, item + ITEM_KIND, kind);
                head = item;
            }
            put32(c, node + NODE_ITEM_LIST, head);
        }
        put32(c, OUT, LIST);
        put32(c, LIST + LIST_COUNT, r.next_u32() % 3);
    }

    // Branches: empty item list; kind != 5 and kind == 5 appends (list growth); loop back-edge
    // with no more items and with more items (event check); every child slot zero and nonzero
    // (recursive gcall, including deeper levels of the forward-only tree). The event_due() true
    // path is not reached here (no event is scheduled in a boundary fixture).
    #[test]
    fn world_sound_collect_subtree_boundary() {
        let seeds = 48;
        fakes::boundary(a_world_sound_collect_subtree, seeds, &|c, seed| {
            c.pc = 0x002b_add0;
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002b_add0, 0);
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            collect_fixture(c, &mut r, seed);
            c.g[A0][0] = sx(NODES);
            c.g[A1][0] = sx(OUT);
        });
    }

    // One branch (the static constructor call): `cWorldSound_StaticInit(1, 0xffff)`, with the
    // callee faked through the override slot.
    #[test]
    fn cworld_sound_global_ctors_boundary() {
        let seeds = 16;
        fakes::boundary(a_cworld_sound_global_ctors, seeds, &|c, seed| {
            fakes::machine(c, seed, MAGIC as u64 ^ 0x002b_aee8, 0);
            c.pc = 0x002b_aee8;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            arm(c);
        });
    }
}
