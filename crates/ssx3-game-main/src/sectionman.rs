//! `sectionman` (main loop and game modes): the `SectionMan` node pool and free-list helpers, the
//! section-queue append walk, and the peak-lighting sky selection from `src/main/sectionman.cpp`.
//!
//! The `SectionMan` object stays in guest RAM at its original layout, reached through the named
//! offsets below: the 50 8-byte pool nodes start at `+0`, `+0x190/+0x194/+0x198` hold the pool
//! words and the free-list head, and `+0x19c/+0x1a0` are the active queue head and count. Calls
//! into other guest functions stay `call_full` calls by address with whole 64-bit argument lanes
//! (same-unit calls included, so the call logs match the generated bodies'), and the jump table
//! stays read at its real address so an unknown table target leaves through `jump_out` with the
//! old argument lanes.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stack
//! frames left open on the `jump_out` path, stale argument lanes for callees that ignore them,
//! incidental register leftovers, and event back-edge timing (native code charges no cycles; the
//! 60 Hz boundary fixtures never make an event due). Floats: none. Kernel services: none. No
//! function is held out of `TYPED`.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `void SectionMan_DequeueSection(SectionMan* self, Node* prev, Node* node)`.
pub(crate) const SECTION_MAN_DEQUEUE_SECTION: u32 = 0x0022_e360;
/// `void* SectionMan_PopFreeNode(SectionMan* self)`.
pub(crate) const SECTION_MAN_POP_FREE_NODE: u32 = 0x0022_e278;
/// `int cIrradianceDataBase_GetIDByName(base, name)`.
const IRRADIANCE_FIND_INDEX: u32 = 0x0038_ac50;

// --- SectionMan layout and constant offsets. ---------------------------------------------------

/// Pool node fields (`8` bytes per node, nodes at `self + 0`).
const NODE_FIELD0: u32 = 0x0;
const NODE_NEXT: u32 = 0x4;
const NODE_SIZE: u32 = 0x8;
/// The pool's 50 nodes carry the tag `49` (`0x31`) in their first word.
const NODE_POOL_TAG: u32 = 0x31;
const NODE_POOL_COUNT: u32 = 0x31;

/// `SectionMan` fields around the node pool and queue.
const SELF_NODE_COUNT: u32 = 0x190;
const SELF_FIELD_194: u32 = 0x194;
const SELF_FREE_LIST: u32 = 0x198;
const SELF_QUEUE_HEAD: u32 = 0x19c;
const SELF_QUEUE_COUNT: u32 = 0x1a0;

/// Structured-loop back-edge addresses (event delivery points).
const INIT_NODE_POOL_LOOP_HEAD: u32 = 0x0022_e240;
const QUEUE_SECTION_LOOP_HEAD: u32 = 0x0022_e2c8;

// --- Peak-lighting constants. ------------------------------------------------------------------

const SELECT_PEAK_LIGHTING_ENTRY: u32 = 0x0022_e180;
const SELECT_PEAK_LIGHTING_END: u32 = 0x0022_e224;
/// Jump table at `0x47b4e0` (22 entries, the real extent up to the next string).
const SKY_TABLE: u32 = 0x0047_b4e0;
/// The five table arms (all other targets leave through `jump_out`).
const SKY_ARM_AC: u32 = 0x0022_e1ac;
const SKY_ARM_C0: u32 = 0x0022_e1c0;
const SKY_ARM_D4: u32 = 0x0022_e1d4;
const SKY_ARM_E8: u32 = 0x0022_e1e8;
const SKY_ARM_FC: u32 = 0x0022_e1fc;
/// Irradiance names in `.rodata` (`0x4a2a20..0x4a2a40`).
const SKY_NAME_DEFAULT: u32 = 0x004a_2a20;
const SKY_NAME_B: u32 = 0x004a_2a28;
const SKY_NAME_C: u32 = 0x004a_2a30;
const SKY_NAME_D: u32 = 0x004a_2a38;
const SKY_NAME_E: u32 = 0x004a_2a40;
/// `D_005047F8` (the irradiance data base) and the `gp`-relative result slot (`D_004A43C4`).
const IRRADIANCE_DATA: u32 = 0x0050_47f8;
const GP_SKY_ID: u32 = 0x12d4;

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

// --- SectionMan_InitNodePool (0x0022e228). -----------------------------------------------------

/// `void SectionMan_InitNodePool(SectionMan* self)` (0x22e228): link the 50 pool nodes at
/// `self + 0` into a free list (`field0 = 49`, `next = &nodes[i + 1]`), then publish the list
/// head, count and cleared queue words. Returns the old body's final `v0` (`49`).
pub fn section_man_init_node_pool(c: &mut Cpu, this: u32) -> u32 {
    c.sw(this.wrapping_add(SELF_FREE_LIST), this as u64);
    let mut node = this;
    let mut next = this.wrapping_add(NODE_SIZE);
    let mut left: i32 = NODE_POOL_COUNT as i32;
    loop {
        c.sw(node.wrapping_add(NODE_NEXT), next as u64);
        left = left.wrapping_sub(1);
        c.sw(node.wrapping_add(NODE_FIELD0), NODE_POOL_TAG as u64);
        next = next.wrapping_add(NODE_SIZE);
        let more = left >= 0;
        node = node.wrapping_add(NODE_SIZE);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, INIT_NODE_POOL_LOOP_HEAD);
        }
    }
    c.sw(this.wrapping_add(SELF_QUEUE_COUNT), 0);
    c.sw(this.wrapping_add(SELF_NODE_COUNT), NODE_POOL_TAG as u64);
    c.sw(this.wrapping_add(SELF_FIELD_194), 0);
    c.sw(this.wrapping_add(SELF_QUEUE_HEAD), 0);
    NODE_POOL_TAG
}

// --- SectionMan_PopFreeNode (0x0022e278). ------------------------------------------------------

/// `void* SectionMan_PopFreeNode(SectionMan* self)` (0x22e278): pop the free-list head at
/// `self + 0x198` and make that node's `next` (`+4`) the new head. Returns the popped pointer
/// (sign-extended as the old `lw` leaves it).
pub fn section_man_pop_free_node(c: &mut Cpu, this: u32) -> u32 {
    let head = c.lw(this.wrapping_add(SELF_FREE_LIST)) as u32;
    let next = c.lw(head.wrapping_add(NODE_NEXT)) as u32;
    c.sw(this.wrapping_add(SELF_FREE_LIST), next as u64);
    head
}

// --- SectionMan_PushFreeNode (0x0022e288). -----------------------------------------------------

/// `void SectionMan_PushFreeNode(SectionMan* self, void* node)` (0x22e288): push `node` onto
/// the free list at `self + 0x198` (storing the old head in `node + 4`). Returns the old head
/// (sign-extended as the old `lw` leaves it).
pub fn section_man_push_free_node(c: &mut Cpu, this: u32, node: u32) -> u32 {
    let head = c.lw(this.wrapping_add(SELF_FREE_LIST)) as u32;
    c.sw(node.wrapping_add(NODE_NEXT), head as u64);
    c.sw(this.wrapping_add(SELF_FREE_LIST), node as u64);
    head
}

// --- SectionMan_QueueSection (0x0022e298). -----------------------------------------------------

/// `void SectionMan_QueueSection(SectionMan* self, int id)` (0x22e298): walk the active queue
/// at `self + 0x19c`, dequeue every node whose id matches `id`, pop a free node, store `id`
/// there and append it after the last non-matching node (or at the head when there was none),
/// then increment the queue count (`self + 0x1a0`). Returns the incremented count.
pub fn section_man_queue_section(c: &mut Cpu, self_full: u64, id_full: u64) -> R<u32> {
    let this = self_full as u32;
    let head = c.lw(this.wrapping_add(SELF_QUEUE_HEAD));
    let mut prev: u64 = 0;
    if head != 0 {
        let mut cur = head;
        let mut cur_id = c.lw(cur as u32);
        loop {
            if cur_id != id_full {
                prev = cur;
                cur = c.lw((cur as u32).wrapping_add(NODE_NEXT));
            } else {
                let next = c.lw((cur as u32).wrapping_add(NODE_NEXT));
                call_full(
                    c,
                    SECTION_MAN_DEQUEUE_SECTION,
                    [self_full, prev, cur, 0, 0, 0, 0, 0],
                )?;
                cur = next;
            }
            if cur == 0 {
                break;
            }
            cur_id = c.lw(cur as u32);
            if event_due(c) {
                deliver_event_here(c, QUEUE_SECTION_LOOP_HEAD);
            }
        }
    }
    let popped = call_full(
        c,
        SECTION_MAN_POP_FREE_NODE,
        [self_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let node = popped as u32;
    c.sw(node, id_full);
    let no_prev = prev == 0;
    c.sw(node.wrapping_add(NODE_NEXT), 0);
    if no_prev {
        c.sw(this.wrapping_add(SELF_QUEUE_HEAD), node as u64);
    } else {
        c.sw((prev as u32).wrapping_add(NODE_NEXT), node as u64);
    }
    let count = c.lw(this.wrapping_add(SELF_QUEUE_COUNT)) as u32;
    let next_count = sx(count.wrapping_add(1));
    c.sw(this.wrapping_add(SELF_QUEUE_COUNT), next_count);
    Ok(next_count as u32)
}

// --- SectionMan_SelectPeakLighting (0x0022e180). -----------------------------------------------

/// `void SectionMan_SelectPeakLighting(SectionMan* self, int sky)` (0x22e180): pick the
/// irradiance name for `sky` (< 22, unsigned 64-bit compare) through the `jr` table at
/// `0x47b4e0` (skies 1/11/18, 2/9/12/19, 3/6/15/20 and 4/7/10/13/16/21 have their own names, the
/// rest the default) and store
/// `cIrradianceDataBase_GetIDByName(0x5047f8, name)` (0x38ac50) at `gp + 0x12d4`. Returns the
/// callee's whole 64-bit `v0`.
pub fn section_man_select_peak_lighting(c: &mut Cpu, sky_full: u64) -> R<u64> {
    let name = if sky_full < 0x16 {
        let entry = (sky_full as u32).wrapping_shl(2).wrapping_add(SKY_TABLE);
        let target = c.lw(entry) as u32;
        match target {
            SKY_ARM_AC => SKY_NAME_B,
            SKY_ARM_C0 => SKY_NAME_C,
            SKY_ARM_D4 => SKY_NAME_D,
            SKY_ARM_E8 => SKY_NAME_E,
            SKY_ARM_FC => SKY_NAME_DEFAULT,
            _ => {
                c.g[A0][0] = sx(target);
                c.jump_out(target, SELECT_PEAK_LIGHTING_ENTRY, SELECT_PEAK_LIGHTING_END);
                return Err(Unwound);
            }
        }
    } else {
        SKY_NAME_DEFAULT
    };
    let result = call_full(
        c,
        IRRADIANCE_FIND_INDEX,
        [sx(IRRADIANCE_DATA), sx(name), 0, 0, 0, 0, 0, 0],
    )?;
    let gp = c.g[GP][0] as u32;
    c.sw(gp.wrapping_add(GP_SKY_ID), result);
    Ok(result)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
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

fn a_section_man_init_node_pool(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = section_man_init_node_pool(c, arg(c, 0));
    done_u32(c, ra, Ok(v));
}

fn a_section_man_pop_free_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = section_man_pop_free_node(c, arg(c, 0));
    done_u32(c, ra, Ok(v));
}

fn a_section_man_push_free_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = section_man_push_free_node(c, arg(c, 0), arg(c, 1));
    done_u32(c, ra, Ok(v));
}

fn a_section_man_queue_section(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = section_man_queue_section(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_section_man_select_peak_lighting(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = section_man_select_peak_lighting(c, arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0022_e228,
        a_section_man_init_node_pool,
        "SectionMan_InitNodePool",
    ),
    (
        0x0022_e278,
        a_section_man_pop_free_node,
        "SectionMan_PopFreeNode",
    ),
    (
        0x0022_e288,
        a_section_man_push_free_node,
        "SectionMan_PushFreeNode",
    ),
    (
        0x0022_e298,
        a_section_man_queue_section,
        "SectionMan_QueueSection",
    ),
    (
        0x0022_e180,
        a_section_man_select_peak_lighting,
        "SectionMan_SelectPeakLighting",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, V0};

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `sectionman`).
    const GATE: u32 = DATA + 0x35b0;
    const MAGIC: u32 = 0x5e24_002c;

    /// This module's private fixture range: `DATA + 0x11c_0000 .. DATA + 0x120_0000`.
    const FIX: u32 = DATA + 0x11c_0000;
    const RESULT: u32 = FIX + 0x3ff00;

    const ENTRY_INIT_NODE_POOL: u32 = 0x0022_e228;
    const ENTRY_POP_FREE_NODE: u32 = 0x0022_e278;
    const ENTRY_PUSH_FREE_NODE: u32 = 0x0022_e288;
    const ENTRY_QUEUE_SECTION: u32 = 0x0022_e298;
    const ENTRY_SELECT_PEAK_LIGHTING: u32 = 0x0022_e180;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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
        arm(c);
        c.bus.write64(RESULT, 0);
        r
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    fn fake_dequeue_section(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dequeue_section),
                ssx3_ee::s05::f_0022e360__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, SECTION_MAN_DEQUEUE_SECTION, ra);
    }

    fn fake_pop_free_node(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_pop_free_node),
                ssx3_ee::s05::f_0022e278__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, SECTION_MAN_POP_FREE_NODE, ra);
    }

    fn fake_irradiance_find_index(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_irradiance_find_index),
                ssx3_ee::s12::f_0038ac50__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, IRRADIANCE_FIND_INDEX, ra);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_0022E360),
                fake_dequeue_section,
                prev_cell(fake_dequeue_section),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_0022E278),
                fake_pop_free_node,
                prev_cell(fake_pop_free_node),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038AC50),
                fake_irradiance_find_index,
                prev_cell(fake_irradiance_find_index),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair_result {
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

    // --- SectionMan_InitNodePool. -------------------------------------------------------------
    // Leaf. Branches: the 50 pool iterations (the comparison stays true for nodes 0..=48 and
    // exits on node 49), and the event back edge (not due under the 60 Hz boundary fixtures).

    pair_result!(
        old_init_node_pool,
        new_init_node_pool,
        ssx3_ee::s05::f_0022e228__generated,
        a_section_man_init_node_pool
    );

    #[test]
    fn section_man_init_node_pool_boundary() {
        fakes::boundary_mapped(
            old_init_node_pool,
            new_init_node_pool,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_INIT_NODE_POOL);
                let this = FIX + 0x1000 + 0x100 * (seed % 4);
                fill(c, &mut r, this, 0x1a4 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SectionMan_PopFreeNode. --------------------------------------------------------------
    // Leaf. No branches: head null (reads the `next` word at `+4` of address 0) or a pool node,
    // with the head stored back and returned sign-extended.

    pair_result!(
        old_pop_free_node,
        new_pop_free_node,
        ssx3_ee::s05::f_0022e278__generated,
        a_section_man_pop_free_node
    );

    #[test]
    fn section_man_pop_free_node_boundary() {
        fakes::boundary_mapped(
            old_pop_free_node,
            new_pop_free_node,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_POP_FREE_NODE);
                let this = FIX + 0x1000 + 0x40 * (seed % 4);
                let head = if seed % 4 == 0 {
                    0
                } else {
                    FIX + 0x2000 + 0x10 * (seed % 3)
                };
                put32(c, this + SELF_FREE_LIST, head);
                if head != 0 {
                    put32(c, head + NODE_NEXT, r.next_u32());
                }
                c.g[A0][0] = high_bits(&mut r, seed / 3) | this as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SectionMan_PushFreeNode. -------------------------------------------------------------
    // Leaf. No branches: free-list head null, a pool pointer, or words with the sign bit and all
    // bits set (the old head is stored into `node + 4` and returned sign-extended).

    pair_result!(
        old_push_free_node,
        new_push_free_node,
        ssx3_ee::s05::f_0022e288__generated,
        a_section_man_push_free_node
    );

    #[test]
    fn section_man_push_free_node_boundary() {
        fakes::boundary_mapped(
            old_push_free_node,
            new_push_free_node,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_PUSH_FREE_NODE);
                let this = FIX + 0x1000 + 0x40 * (seed % 4);
                let node = FIX + 0x2000 + 0x10 * (seed % 3);
                let head = match seed % 4 {
                    0 => 0,
                    1 => FIX + 0x2100,
                    2 => 0x8000_0000,
                    _ => 0xffff_ffff,
                };
                put32(c, this + SELF_FREE_LIST, head);
                fill(c, &mut r, node, 2);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 3) | node as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SectionMan_QueueSection. ------------------------------------------------------------
    // Branches: empty queue head; walk with non-matching nodes, a single match with prev null
    // and with prev non-null, repeated matches, and matches separated by non-matching nodes;
    // whole 64-bit id comparison (a sign-extended 0xffffffff id matches, a non-canonical upper
    // half does not); final append at the head or after the last non-matching node; queue count
    // increment; fake dequeue/pop calls and fakes; event back edge (not due at 60 Hz).

    pair_result!(
        old_queue_section,
        new_queue_section,
        ssx3_ee::s05::f_0022e298__generated,
        a_section_man_queue_section
    );

    #[test]
    fn section_man_queue_section_boundary() {
        fakes::boundary(old_queue_section, new_queue_section, 160, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_QUEUE_SECTION);
            let this = FIX + 0x1000 + 0x40 * (seed % 4);
            fill(c, &mut r, this, 0x1a4 / 4);
            let mode = (seed / 4) % 8;
            let mut ids = [0u32; 4];
            let n: usize;
            let id_full: u64;
            match mode {
                0 => {
                    n = 0;
                    id_full = 0x55;
                }
                1 => {
                    n = 3;
                    ids[0] = 3;
                    ids[1] = 3;
                    ids[2] = 1;
                    id_full = 3;
                }
                2 => {
                    n = 2;
                    ids[0] = 1;
                    ids[1] = 3;
                    id_full = 3;
                }
                3 => {
                    n = 3;
                    ids[0] = 3;
                    ids[1] = 1;
                    ids[2] = 3;
                    id_full = 3;
                }
                4 => {
                    n = 2;
                    ids[0] = 4;
                    ids[1] = 5;
                    id_full = 3;
                }
                5 => {
                    n = 2;
                    ids[0] = 0xffff_ffff;
                    ids[1] = 2;
                    id_full = u64::MAX;
                }
                6 => {
                    n = 1;
                    ids[0] = 2;
                    id_full = 0x0000_0001_0000_0002;
                }
                _ => {
                    n = 4;
                    ids[0] = 7;
                    ids[1] = 3;
                    ids[2] = 3;
                    ids[3] = 8;
                    id_full = 3;
                }
            }
            let base = FIX + 0x2000;
            for k in 0..n {
                let node = base + 0x10 * k as u32;
                put32(c, node + NODE_FIELD0, ids[k]);
                put32(
                    c,
                    node + NODE_NEXT,
                    if k + 1 < n {
                        base + 0x10 * (k as u32 + 1)
                    } else {
                        0
                    },
                );
            }
            put32(c, this + SELF_QUEUE_HEAD, if n == 0 { 0 } else { base });
            put32(c, this + SELF_QUEUE_COUNT, r.next_u32());
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = id_full;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- SectionMan_SelectPeakLighting. -------------------------------------------------------
    // Branches: every table arm for skies 0..=21 (all five name pointers), the out-of-range
    // default for skies 22, 0x40, 0xffff_ffff, 0x1_0000_0001 (high-bit whole compare) and
    // u64::MAX, and a forged table entry leaving through jump_out (with a low and a high-bit
    // target). Fake cIrradianceDataBase_GetIDByName call and return stored at gp + 0x12d4.

    pair_result!(
        old_select_peak_lighting,
        new_select_peak_lighting,
        ssx3_ee::s05::f_0022e180__generated,
        a_section_man_select_peak_lighting
    );

    #[test]
    fn section_man_select_peak_lighting_boundary() {
        fakes::boundary(
            old_select_peak_lighting,
            new_select_peak_lighting,
            216,
            &|c, seed| {
                let _ = prepare(c, seed, ENTRY_SELECT_PEAK_LIGHTING);
                let arms: [u32; 22] = [
                    SKY_ARM_FC, SKY_ARM_AC, SKY_ARM_C0, SKY_ARM_D4, SKY_ARM_E8, SKY_ARM_FC,
                    SKY_ARM_D4, SKY_ARM_E8, SKY_ARM_FC, SKY_ARM_C0, SKY_ARM_E8, SKY_ARM_AC,
                    SKY_ARM_C0, SKY_ARM_E8, SKY_ARM_FC, SKY_ARM_D4, SKY_ARM_E8, SKY_ARM_FC,
                    SKY_ARM_AC, SKY_ARM_C0, SKY_ARM_D4, SKY_ARM_E8,
                ];
                for (i, a) in arms.iter().enumerate() {
                    put32(c, SKY_TABLE + 4 * i as u32, *a);
                }
                if (seed / 27) % 2 == 0 {
                    let bogus = match (seed / 54) % 3 {
                        0 => 0x0022_e100,
                        1 => 0x8000_0001,
                        _ => 0xdead_beef,
                    };
                    put32(c, SKY_TABLE + 4 * 21, bogus);
                }
                let skies: [u64; 27] = [
                    0,
                    1,
                    2,
                    3,
                    4,
                    5,
                    6,
                    7,
                    8,
                    9,
                    10,
                    11,
                    12,
                    13,
                    14,
                    15,
                    16,
                    17,
                    18,
                    19,
                    20,
                    21,
                    22,
                    0x40,
                    0x0000_0000_ffff_ffff,
                    0x0000_0001_0000_0001,
                    u64::MAX,
                ];
                c.g[A0][0] = (FIX + 0x100) as u64;
                c.g[A1][0] = skies[(seed as usize) % skies.len()];
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }
}
