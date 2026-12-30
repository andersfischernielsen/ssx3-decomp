//! `src/camera/cameraalgolist.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-camera-cameraalgolist-1`): the camera algorithm list (`AlgorithmList`: a doubly
//! linked list of 0x1c-byte nodes, each holding one algorithm object).
//!
//! The list and its nodes stay in guest RAM where the register-level camera code still reads
//! them, through named offsets: the list is `{ Node* head; int count; }`; a node is
//! `{ void* payload (+0); float is_cut (+4); float blend (+8); Node* prev (+0x10);
//! Node* next (+0x14); int arg_or_owned (+0x18) }`.
//!
//! Calls into code that is still register-level stay `gcall`s by address (the algorithm's
//! virtual methods, the allocator and `operator delete`), so the call logs match the old
//! bodies'. The allocation is `EA_MemAllocNamed(0x1c, "AlgorithmList::Node", 0x20000000, 0)`.
//!
//! Floats: the blend is only compared (`c.eq.s` against 1.0, through [`FpuF32`]) and stored as
//! it came; `f12` is untouched, so the algorithm's prepare method sees the caller's blend in
//! `f12` as it did.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the clear loop, stack
//! frames, the FCC bit the blend comparison latched, and the scratch values the old bodies left
//! in registers. The stale `a1` of the `operator delete` calls (a value the callee does not
//! take) is not passed.

use crate::abi::set_ret;
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

// --- Guest data. -------------------------------------------------------------------------------

// The list (`AlgorithmList`).
const LIST_HEAD: u32 = 0x0;
const LIST_COUNT: u32 = 0x4;

// A node (`AlgorithmList::Node`, 0x1c bytes).
const NODE_PAYLOAD: u32 = 0x0;
/// 1.0 when the node's blend is exactly 1.0 (a cut), else 0.
const NODE_IS_CUT: u32 = 0x4;
const NODE_BLEND: u32 = 0x8;
const NODE_PREV: u32 = 0x10;
const NODE_NEXT: u32 = 0x14;
/// The `arg` given to `Push`; non-zero means the node owns its payload (it is destroyed
/// through the payload's virtual destructor when the node goes).
const NODE_ARG: u32 = 0x18;
const NODE_SIZE: u32 = 0x1c;
/// The allocation tag of a node (`0x460000 - 0x4e10`).
const NODE_TAG: u32 = 0x0045_b1f0;
const ALLOC_FLAGS: u32 = 0x2000_0000;

// A payload (an algorithm object): its method table at `+0x10`, slot `+0x20` (the prepare
// method, called by `Push`) and slot `+0x8` (the deleting destructor).
const PAYLOAD_VTABLE: u32 = 0x10;
const VT_PREPARE: u32 = 0x20;
const VT_DTOR: u32 = 0x8;
/// The destructor's "delete too" flags argument.
const DTOR_FLAGS: u32 = 3;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// A method-table slot `{ i16 delta; i16; u32 fn }` of `obj`'s table at `obj + PAYLOAD_VTABLE`:
/// the adjusted `this` and the method.
fn slot(c: &mut Cpu, obj: u32, off: u32) -> (u32, u32) {
    let vt = rd32(c, obj.wrapping_add(PAYLOAD_VTABLE));
    let delta = c.lh(vt.wrapping_add(off)) as u32;
    let func = rd32(c, vt.wrapping_add(off + 4));
    (obj.wrapping_add(delta), func)
}

// --- The list. ---------------------------------------------------------------------------------

/// `void AlgorithmList_Push(AlgorithmList* list, void* payload, void* arg, float blend)`
/// (0x15c988): run the payload's prepare method, allocate a node and link it at the head. The
/// node remembers the blend (and `1.0` as a flag when the blend is exactly 1.0).
pub fn algorithm_list_push(c: &mut Cpu, list: u32, payload: u32, arg: u32, blend: FpuF32) -> R<()> {
    let (this, prepare) = slot(c, payload, VT_PREPARE);
    // The method is also handed the caller's `a1`/`a2` (the payload and the argument): the old
    // body leaves them set.
    gcall(c, prepare, [this, payload, arg])?;
    let node =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, NODE_SIZE, NODE_TAG, ALLOC_FLAGS, 0)?;
    wr32(c, node + NODE_ARG, arg);
    wr32(c, node + NODE_PAYLOAD, payload);
    wr32(c, node + NODE_PREV, 0);
    wr32(c, node + NODE_NEXT, 0);
    let cut = if blend.eq_s(FpuF32::ONE) {
        FpuF32::ONE.0
    } else {
        0
    };
    wr32(c, node + NODE_IS_CUT, cut);
    wr32(c, node + NODE_BLEND, blend.0);
    let head = rd32(c, list + LIST_HEAD);
    if head != 0 {
        wr32(c, head + NODE_PREV, node);
    }
    let count = rd32(c, list + LIST_COUNT);
    let old_head = rd32(c, list + LIST_HEAD);
    wr32(c, list + LIST_HEAD, node);
    wr32(c, list + LIST_COUNT, count.wrapping_add(1));
    wr32(c, node + NODE_NEXT, old_head);
    Ok(())
}

/// Destroy a node's payload (when it owns one) and free the node: the shared tail of `Remove`
/// and `Clear`. The payload's destructor runs only when the node's `arg` word is non-zero.
fn release_node(c: &mut Cpu, node: u32) -> R<()> {
    let payload = rd32(c, node + NODE_PAYLOAD);
    if payload != 0 && rd32(c, node + NODE_ARG) != 0 {
        let (this, dtor) = slot(c, payload, VT_DTOR);
        gcall(c, dtor, [this, DTOR_FLAGS, payload])?;
    }
    wr32(c, node + NODE_PAYLOAD, 0);
    wr32(c, node + NODE_ARG, 0);
    ssx3_game_mem::delete::call_builtin_delete_a(c, node)?;
    Ok(())
}

/// `AlgorithmList::Node* AlgorithmList_Remove(AlgorithmList* list, Node* n)` (0x15ca50): unlink
/// the node, destroy its payload (if it owns it), free it and drop the count. Returns the node
/// that followed it.
pub fn algorithm_list_remove(c: &mut Cpu, list: u32, node: u32) -> R<u32> {
    let prev = rd32(c, node + NODE_PREV);
    let next = rd32(c, node + NODE_NEXT);
    if prev == 0 {
        wr32(c, list + LIST_HEAD, next);
    } else {
        wr32(c, prev + NODE_NEXT, next);
    }
    let after = rd32(c, node + NODE_NEXT);
    if after != 0 {
        let back = rd32(c, node + NODE_PREV);
        wr32(c, after + NODE_PREV, back);
    }
    if node != 0 {
        release_node(c, node)?;
    }
    let count = rd32(c, list + LIST_COUNT);
    wr32(c, list + LIST_COUNT, count.wrapping_sub(1));
    Ok(next)
}

/// `void AlgorithmList_Clear(AlgorithmList* list)` (0x15cb08): destroy every node (and the
/// payloads the nodes own) and empty the list.
pub fn algorithm_list_clear(c: &mut Cpu, list: u32) -> R<()> {
    let mut node = rd32(c, list + LIST_HEAD);
    if node == 0 {
        wr32(c, list + LIST_HEAD, 0);
    } else {
        loop {
            let next = rd32(c, node + NODE_NEXT);
            release_node(c, node)?;
            node = next;
            if node == 0 {
                wr32(c, list + LIST_HEAD, 0);
                break;
            }
        }
    }
    wr32(c, list + LIST_COUNT, 0);
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// [`done`] for a function without a result.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_algorithm_list_push(c: &mut Cpu) {
    adapt(c, e_algorithm_list_push)
}

fn e_algorithm_list_push(c: &mut Cpu, a: &Args) -> Done {
    algorithm_list_push(c, a.w(0), a.w(1), a.w(2), a.f(0))?;
    Ok(Out::VOID)
}

fn a_algorithm_list_remove(c: &mut Cpu) {
    adapt(c, e_algorithm_list_remove)
}

fn e_algorithm_list_remove(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(algorithm_list_remove(c, a.w(0), a.w(1))?))
}

fn a_algorithm_list_clear(c: &mut Cpu) {
    adapt(c, e_algorithm_list_clear)
}

fn e_algorithm_list_clear(c: &mut Cpu, a: &Args) -> Done {
    algorithm_list_clear(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// AlgorithmList_Clear called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_algorithm_list_clear(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015cb08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_algorithm_list_clear)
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
        let ra = c.g[RA][0];
        let r = algorithm_list_clear(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AlgorithmList_Remove called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_algorithm_list_remove(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015ca50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_algorithm_list_remove)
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
        let r = algorithm_list_remove(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AlgorithmList_Push called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_algorithm_list_push(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015c988;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_algorithm_list_push)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = algorithm_list_push(c, x0, x1, x2, ssx3_game_base::ps2f::FpuF32(f0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0015_c988, a_algorithm_list_push, "AlgorithmList_Push"),
    (0x0015_ca50, a_algorithm_list_remove, "AlgorithmList_Remove"),
    (0x0015_cb08, a_algorithm_list_clear, "AlgorithmList_Clear"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 300;
    /// The gate word of the fakes and where the wrapper stores `v0`.
    const GATE: u32 = DATA + 0x5000;
    const MAGIC: u32 = 0xca11_0001;
    const RES: u32 = DATA + 0x5100;
    /// The memory the faked allocator hands out.
    const NEWMEM: u32 = DATA + 0x4000;
    /// The list, the nodes (0x40 apart), the payloads (0x40 apart), the method tables.
    const LIST: u32 = DATA + 0x100;
    const NODES: u32 = DATA + 0x200;
    const PAYLOADS: u32 = DATA + 0x1000;
    const VTABLES: u32 = DATA + 0x2000;

    fn store_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0] as u32;
        c.bus.write32(RES, v);
    }

    fn remove_typed(c: &mut Cpu) {
        store_v0(c, a_algorithm_list_remove);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0xca11_0000 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// `EA_MemAllocNamed`: answers `NEWMEM`.
    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, NEWMEM);
    }

    /// `__builtin_delete`: does nothing.
    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, 0);
    }

    /// Hook the fakes into the override slots (once per process) and gate them on for this
    /// machine.
    fn arm(c: &mut Cpu) {
        hook(0x0031_7d70, fake_alloc);
        hook(0x0031_7e50, fake_delete);
        c.bus.write32(GATE, MAGIC);
    }

    /// A payload at `PAYLOADS + 0x40 * i` with a method table whose slot `off` has a random
    /// (aligned) `this` adjustment and the fake target `FAKE + 0x10 * i`.
    fn payload(c: &mut Cpu, r: &mut Rng, i: u32, off: u32) -> u32 {
        let obj = PAYLOADS + 0x40 * i;
        let vt = VTABLES + 0x40 * i;
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(vt + off, delta as u16);
        c.bus.write32(vt + off + 4, fakes::FAKE + 0x10 * i);
        c.bus.write32(obj + PAYLOAD_VTABLE, vt);
        obj
    }

    /// The blend: exactly 1.0 (the cut flag), other ordinary values, arbitrary bits.
    fn blend_bits(r: &mut Rng) -> u32 {
        match r.next_u32() % 5 {
            0 | 1 => 0x3f80_0000,
            2 => 0x3f00_0000,
            3 => 0,
            _ => r.edge_f32(),
        }
    }

    /// Empty and non-empty lists (the old head gets its `prev` set), any count, a cut and other
    /// blends, zero and non-zero `arg`.
    #[test]
    fn algorithm_list_push_boundary() {
        run(a_algorithm_list_push, 0x0015_c988, SEEDS, &|c, r, seed| {
            let obj = payload(c, r, 0, VT_PREPARE);
            put32(c, LIST, if seed % 3 == 0 { 0 } else { NODES });
            put32(c, LIST + 4, pick(r, &[0, 1, 2, 7, 0xffff_ffff]));
            c.f[12] = blend_bits(r);
            let extra = r.next_u32();
            let a = pick(r, &[0, 1, 0x1234_5678, extra]);
            args(c, &[LIST, obj, a]);
        });
    }

    /// A node with every combination of previous, next, payload and ownership; the payload's
    /// destructor method (a fake) runs only when the node owns it.
    #[test]
    fn algorithm_list_remove_boundary() {
        run(remove_typed, 0x0015_ca50, SEEDS, &|c, r, seed| {
            let node = NODES + 0x40;
            let prev = if seed & 1 == 0 { 0 } else { NODES };
            let next = if seed & 2 == 0 { 0 } else { NODES + 0x80 };
            put32(c, LIST, if prev == 0 { node } else { NODES });
            put32(c, LIST + 4, pick(r, &[0, 1, 2, 5, 0xffff_ffff]));
            put32(c, node + NODE_PREV, prev);
            put32(c, node + NODE_NEXT, next);
            let obj = if seed & 4 == 0 {
                0
            } else {
                payload(c, r, 0, VT_DTOR)
            };
            put32(c, node + NODE_PAYLOAD, obj);
            put32(c, node + NODE_ARG, if seed & 8 == 0 { 0 } else { 1 });
            args(c, &[LIST, node]);
        });
    }

    /// Empty list; one to three nodes, each with or without a payload and with or without
    /// ownership.
    #[test]
    fn algorithm_list_clear_boundary() {
        run(a_algorithm_list_clear, 0x0015_cb08, SEEDS, &|c, r, seed| {
            let n = seed % 4;
            put32(c, LIST + 4, pick(r, &[0, 1, 2, 3, 9]));
            let mut next = 0;
            for i in (0..n).rev() {
                let node = NODES + 0x40 * i;
                let obj = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    payload(c, r, i, VT_DTOR)
                };
                put32(c, node + NODE_PAYLOAD, obj);
                put32(c, node + NODE_NEXT, next);
                put32(c, node + NODE_ARG, pick(r, &[0, 1, 1]));
                next = node;
            }
            put32(c, LIST, next);
            args(c, &[LIST]);
        });
    }
}
