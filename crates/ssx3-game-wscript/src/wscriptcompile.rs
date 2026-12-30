//! `src/wscript/wscriptcompile.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-wscript-wscriptcompile-1`): the instance manager (`InstancesMan`: constructor,
//! destructor, `Alloc`, `AllocByHandle`, `Free`).
//!
//! State stays in guest RAM where the register-level code still reads it, through named
//! offsets:
//!
//! - `InstancesMan`: the type byte at `+0` (the constructor stores the whole section-id word),
//!   the instance count at `+4`, the head of the free list at `+8` (instances are linked through
//!   their first word) and the instance table (owned) at `+0xc`.
//! - An instance (0xb0 bytes): the free link at `+0`, a flags word at `+8` (`0x2000`: in use)
//!   and the handle word at `+0x78`: the manager's type byte, then the instance index
//!   (`(address - table) / 0xb0`, computed as the compiler does, by the multiplicative inverse)
//!   from bit 8. Free instances carry `-1` at `+0x78`, `0` at `+0x7c`, `0xff` at `+0x7d` and
//!   `-1` at `+0x7e`.
//!
//! Calls into code that is still register-level are `gcall`s by address (the allocator, the
//! two deletes). The destructor passes its `flags` argument on to both deletes, as the old body
//! leaves `a1` set.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! saved registers, the scratch values the old bodies left in registers, `LO`/`HI` after the
//! index multiplies. `Alloc` on an empty free list runs on instance 0 (low memory), as the old
//! body does; nothing guards it there either.

/// `operator new[]` with a name tag (`operator_new_named(size, name, flags, 0)`).
#[cfg(test)]
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
/// `__builtin_delete(ptr)`.
#[cfg(test)]
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// The array delete (`__builtin_vec_delete(ptr)`, the engine's free).
#[cfg(test)]
const BUILTIN_VEC_DELETE: u32 = 0x0031_7e98;
use crate::abi::set_ret;
use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

// --- Guest data. -------------------------------------------------------------------------------

// `InstancesMan`.
const MAN_TYPE: u32 = 0x0;
const MAN_COUNT: u32 = 0x4;
const MAN_FREE: u32 = 0x8;
const MAN_TABLE: u32 = 0xc;

// An instance.
const INST_NEXT: u32 = 0x0;
const INST_FLAGS: u32 = 0x8;
const INST_HANDLE: u32 = 0x78;
const INST_RESET_A: u32 = 0x7c;
const INST_RESET_B: u32 = 0x7d;
const INST_RESET_C: u32 = 0x7e;
const INST_SIZE: u32 = 0xb0;
/// The flag of an instance in use.
const FLAG_USED: u32 = 0x2000;
/// The allocation tag of the table (`0x490000 - 0x1740`).
const TABLE_ALLOC_NAME: u32 = 0x0048_e8c0;
/// The flags of the table allocation.
const ALLOC_FLAGS: u32 = 0x2000_0000;
/// The inverse of `0xb0 >> 4` modulo 2^32 (`0xb0 = 11 << 4`): the compiler's division by 0xb0.
const INDEX_MUL: u32 = 0xba2e_8ba3;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rd8(c: &mut Cpu, a: u32) -> u32 {
    c.lbu(a) as u32
}

fn wr8(c: &mut Cpu, a: u32, v: u32) {
    c.sb(a, v as u64);
}

fn wr16(c: &mut Cpu, a: u32, v: u32) {
    c.sh(a, v as u64);
}

/// The table index of `inst`, as the compiled division by 0xb0 computes it.
fn index_of(inst: u32, table: u32) -> i32 {
    (inst.wrapping_sub(table).wrapping_mul(INDEX_MUL) as i32) >> 4
}

/// The handle word of the instance `inst`: the type byte, then its index in the table.
fn handle(ty: u32, inst: u32, table: u32) -> u32 {
    ty | ((index_of(inst, table) as u32) << 8)
}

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

// --- The instance manager. ---------------------------------------------------------------------

/// `void* InstancesMan_Alloc(InstancesMan* man)` (0x351170): pop the head of the free list,
/// mark it used and rebuild its handle word.
pub fn instances_man_alloc(c: &mut Cpu, man: u32) -> u32 {
    let inst = rd32(c, man.wrapping_add(MAN_FREE));
    if inst != 0 {
        let next = rd32(c, inst.wrapping_add(INST_NEXT));
        wr32(c, man.wrapping_add(MAN_FREE), next);
    }
    let ty = rd8(c, man.wrapping_add(MAN_TYPE));
    let flags = rd32(c, inst.wrapping_add(INST_FLAGS));
    wr8(c, inst.wrapping_add(INST_HANDLE), ty);
    let table = rd32(c, man.wrapping_add(MAN_TABLE));
    let ty = rd8(c, inst.wrapping_add(INST_HANDLE));
    wr32(c, inst.wrapping_add(INST_FLAGS), flags | FLAG_USED);
    wr32(c, inst.wrapping_add(INST_HANDLE), handle(ty, inst, table));
    inst
}

/// `void InstancesMan_Free(InstancesMan* man, void* inst)` (0x351260): push `inst` on the free
/// list.
pub fn instances_man_free(c: &mut Cpu, man: u32, inst: u32) {
    let head = rd32(c, man.wrapping_add(MAN_FREE));
    wr32(c, inst, head);
    wr32(c, man.wrapping_add(MAN_FREE), inst);
}

/// `void InstancesMan_dtor(InstancesMan* self, int flags)` (0x351120): free the instance table
/// and, when `flags & 1`, the object.
pub fn instances_man_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    let table = rd32(c, this.wrapping_add(MAN_TABLE));
    if table != 0 {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, table)?;
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void* InstancesMan_AllocByHandle(InstancesMan* self, unsigned id)` (0x3511d0): unlink the
/// free instance whose table index is `id >> 8`, tag it with the manager's type and rebuild its
/// handle word; 0 when there is none.
pub fn instances_man_alloc_by_handle(c: &mut Cpu, this: u32, id: u32) -> u32 {
    let mut node = rd32(c, this.wrapping_add(MAN_FREE));
    if node == 0 {
        return 0;
    }
    let want = id >> 8;
    // The link that points at `node` (the list head to begin with).
    let mut link = this.wrapping_add(MAN_FREE);
    loop {
        let table = rd32(c, this.wrapping_add(MAN_TABLE));
        if index_of(node, table) as u32 == want {
            break;
        }
        link = node;
        node = rd32(c, node.wrapping_add(INST_NEXT));
        if node == 0 {
            return 0;
        }
    }
    let next = rd32(c, node.wrapping_add(INST_NEXT));
    wr32(c, link, next);
    let ty = rd8(c, this.wrapping_add(MAN_TYPE));
    let flags = rd32(c, node.wrapping_add(INST_FLAGS));
    wr8(c, node.wrapping_add(INST_HANDLE), ty);
    wr32(c, node.wrapping_add(INST_FLAGS), flags | FLAG_USED);
    let table = rd32(c, this.wrapping_add(MAN_TABLE));
    wr32(c, node.wrapping_add(INST_HANDLE), handle(ty, node, table));
    node
}

/// `InstancesMan* InstancesMan_ctor(InstancesMan* self, int sectionId, int count)` (0x351030):
/// allocate `count` instance records, reset their keyword fields and chain them into the free
/// list (each is pushed on the head in turn, so the last record ends up first). Returns `self`.
pub fn instances_man_ctor(c: &mut Cpu, this: u32, section_id: u32, count: u32) -> R<u32> {
    wr32(c, this.wrapping_add(MAN_TYPE), section_id);
    wr32(c, this.wrapping_add(MAN_COUNT), count);
    let size = count.wrapping_mul(INST_SIZE);
    let table = ssx3_game_mem::allocate::call_operator_new_named_a(
        c,
        size,
        TABLE_ALLOC_NAME,
        ALLOC_FLAGS,
        0,
    )?;
    if count != 0 {
        let mut inst = table;
        for _ in 0..count {
            wr32(c, inst.wrapping_add(INST_HANDLE), 0xffff_ffff);
            wr8(c, inst.wrapping_add(INST_RESET_A), 0);
            wr8(c, inst.wrapping_add(INST_RESET_B), 0xff);
            wr16(c, inst.wrapping_add(INST_RESET_C), 0xffff);
            inst = inst.wrapping_add(INST_SIZE);
        }
    }
    wr32(c, this.wrapping_add(MAN_TABLE), table);
    wr32(c, this.wrapping_add(MAN_FREE), 0);
    let n = rd32(c, this.wrapping_add(MAN_COUNT)) as i32;
    if n > 0 {
        let mut offset = 0u32;
        let mut i = 0i32;
        loop {
            let base = rd32(c, this.wrapping_add(MAN_TABLE));
            i = i.wrapping_add(1);
            let head = rd32(c, this.wrapping_add(MAN_FREE));
            wr32(c, base.wrapping_add(offset), head);
            let base = rd32(c, this.wrapping_add(MAN_TABLE));
            wr32(c, this.wrapping_add(MAN_FREE), base.wrapping_add(offset));
            let n = rd32(c, this.wrapping_add(MAN_COUNT)) as i32;
            offset = offset.wrapping_add(INST_SIZE);
            if i >= n {
                break;
            }
        }
    }
    Ok(this)
}

// --- Register adapters. ------------------------------------------------------------------------

fn a_instances_man_dtor(c: &mut Cpu) {
    adapt(c, e_instances_man_dtor)
}

fn e_instances_man_dtor(c: &mut Cpu, a: &Args) -> Done {
    instances_man_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_instances_man_alloc(c: &mut Cpu) {
    adapt(c, e_instances_man_alloc)
}

fn e_instances_man_alloc(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(instances_man_alloc(c, a.w(0))))
}

fn a_instances_man_alloc_by_handle(c: &mut Cpu) {
    adapt(c, e_instances_man_alloc_by_handle)
}

fn e_instances_man_alloc_by_handle(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(instances_man_alloc_by_handle(c, a.w(0), a.w(1))))
}

fn a_instances_man_free(c: &mut Cpu) {
    adapt(c, e_instances_man_free)
}

fn e_instances_man_free(c: &mut Cpu, a: &Args) -> Done {
    instances_man_free(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_instances_man_ctor(c: &mut Cpu) {
    adapt(c, e_instances_man_ctor)
}

fn e_instances_man_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(instances_man_ctor(c, a.w(0), a.w(1), a.w(2))?))
}

/// The replacements of this unit: (address, adapter, name).
/// InstancesMan_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_instances_man_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00351030;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_instances_man_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = instances_man_ctor(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// InstancesMan_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_instances_man_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00351120;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_instances_man_dtor)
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
        let r = instances_man_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0035_1120, a_instances_man_dtor, "InstancesMan_dtor"),
    (0x0035_1170, a_instances_man_alloc, "InstancesMan_Alloc"),
    (
        0x0035_11d0,
        a_instances_man_alloc_by_handle,
        "InstancesMan_AllocByHandle",
    ),
    (0x0035_1260, a_instances_man_free, "InstancesMan_Free"),
    (0x0035_1030, a_instances_man_ctor, "InstancesMan_ctor"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 200;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x6000;
    /// The gate of the fake callees (the real bodies run when it is off) and its call counter.
    /// (This file's own gate word and magic: other units of the crate hook the same slots.)
    const GATE: u32 = DATA + 0x5c00;
    const COUNTER: u32 = DATA + 0x5c04;
    const MAGIC: u32 = 0x5c0d_a001;
    /// The table the faked allocator hands out.
    const TABLE: u32 = DATA + 0x8000;
    /// The manager (the object under test).
    const MAN: u32 = DATA + 0x100;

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

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended); the
    /// others are zero (the old bodies pass entry registers on to their callees, which the call
    /// log compares).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = sx(a.get(i).copied().unwrap_or(0));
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
                let mut r = fakes::machine(c, seed, 0x5c0d_a000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`). --------------------------------------------------------

    /// What a fake callee answers: the allocator the table, the deletes nothing.
    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let v0 = match addr {
            OPERATOR_NEW_NAMED => TABLE,
            _ => 0,
        };
        c.g[V0][0] = sx(v0);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gate_fakes {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake_answer(c, $addr);
                }
            )*
            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gate_fakes! {
        (fk_new, PV_NEW, OPERATOR_NEW_NAMED, ssx3_ee::s10::OVERRIDE_00317E30, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_delete, PV_DELETE, BUILTIN_DELETE, ssx3_ee::s10::OVERRIDE_00317E50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_vec_delete, PV_VEC_DELETE, BUILTIN_VEC_DELETE, ssx3_ee::s10::OVERRIDE_00317E98, ssx3_game_base::difftest::fakes::deleted_body),
    }

    // --- Fixtures. -------------------------------------------------------------------------------

    /// A manager over the instance table at `tbl`, with a random type word and count, and a
    /// free list of the instances `order` (indices into the table, in list order); every word
    /// of each of those instances random.
    fn manager(c: &mut Cpu, r: &mut Rng, tbl: u32, order: &[u32]) {
        let ty = r.next_u32();
        put32(c, MAN + MAN_TYPE, ty);
        put32(c, MAN + MAN_COUNT, r.next_u32());
        put32(c, MAN + MAN_TABLE, tbl);
        let at = |k: u32| tbl + INST_SIZE * k;
        put32(c, MAN + MAN_FREE, order.first().map_or(0, |&k| at(k)));
        for (i, &k) in order.iter().enumerate() {
            for w in 0..(INST_SIZE / 4) {
                let v = r.next_u32();
                put32(c, at(k) + 4 * w, v);
            }
            let next = order.get(i + 1).map_or(0, |&n| at(n));
            put32(c, at(k) + INST_NEXT, next);
        }
    }

    // --- Tests. ---------------------------------------------------------------------------------

    /// A free list of one to three instances at random table indices (so the handle index
    /// varies); a table at two places; and, one seed in four, an empty free list (the old body
    /// runs on instance 0 in low memory, and so does the typed one). Branches: head present,
    /// head absent.
    #[test]
    fn instances_man_alloc_boundary() {
        store_v0!(t, a_instances_man_alloc);
        run(t, 0x0035_1170, SEEDS, &|c, r, seed| {
            let tbl = if seed % 5 == 4 {
                DATA + 0x5000
            } else {
                DATA + 0x1000
            };
            let order: Vec<u32> = if seed % 4 == 0 {
                vec![]
            } else {
                let n = 1 + r.next_u32() % 3;
                (0..n).map(|i| 1 + 3 * i + r.next_u32() % 3).collect()
            };
            manager(c, r, tbl, &order);
            if order.is_empty() {
                // Instance 0 lives in low memory: random contents there.
                for w in [2u32, 0x1e] {
                    let v = r.next_u32();
                    put32(c, 4 * w, v);
                }
            }
            args(c, &[MAN]);
        });
    }

    #[test]
    fn instances_man_free_boundary() {
        run(a_instances_man_free, 0x0035_1260, SEEDS, &|c, r, _| {
            put32(c, MAN + MAN_FREE, r.next_u32() & !3);
            let inst = DATA + 0x1000 + INST_SIZE * (r.next_u32() % 5);
            put32(c, inst, r.next_u32());
            args(c, &[MAN, inst]);
        });
    }

    /// No table (nothing freed), a table; flags with and without bit 0 (also bits above it).
    /// Branches: table null / set, delete of the object taken / not.
    #[test]
    fn instances_man_dtor_boundary() {
        run(a_instances_man_dtor, 0x0035_1120, SEEDS, &|c, r, _| {
            arm(c);
            let tbl = pick(r, &[0, TABLE, TABLE + 0x40]);
            put32(c, MAN + MAN_TABLE, tbl);
            let flags = pick(r, &[0, 1, 2, 3, 0x8000_0001]);
            args(c, &[MAN, flags]);
        });
    }

    /// Free lists of zero to four instances; the id picks the first, the last, a missing one
    /// (the walk ends) or a random one. Branches: empty list, match at the head, match later,
    /// walk to the end without a match.
    #[test]
    fn instances_man_alloc_by_handle_boundary() {
        store_v0!(t, a_instances_man_alloc_by_handle);
        run(t, 0x0035_11d0, SEEDS, &|c, r, seed| {
            let n = if seed % 7 == 0 {
                0
            } else {
                1 + r.next_u32() % 4
            };
            let order: Vec<u32> = (0..n).map(|i| 2 * i + r.next_u32() % 2).collect();
            manager(c, r, DATA + 0x1000, &order);
            let low = r.next_u32() & 0xff;
            let any = r.next_u32();
            let id = match (r.next_u32() % 4, order.len()) {
                (0, k) if k > 0 => (order[0] << 8) | low,
                (1, k) if k > 0 => (order[k - 1] << 8) | low,
                (2, _) => (60 << 8) | low,
                _ => any,
            };
            args(c, &[MAN, id]);
        });
    }

    /// 0 to 5 instances (an empty table, one, several); random section ids; the allocator is
    /// faked (it hands out the table, random words in it first). Branches: no instances (both
    /// loops skipped), several.
    #[test]
    fn instances_man_ctor_boundary() {
        store_v0!(t, a_instances_man_ctor);
        run(t, 0x0035_1030, SEEDS, &|c, r, seed| {
            arm(c);
            for w in 0..(6 * INST_SIZE / 4) {
                let v = r.next_u32();
                put32(c, TABLE + 4 * w, v);
            }
            for w in 0..4 {
                let v = r.next_u32();
                put32(c, MAN + 4 * w, v);
            }
            let id = r.next_u32();
            args(c, &[MAN, id, seed % 6]);
        });
    }
}
