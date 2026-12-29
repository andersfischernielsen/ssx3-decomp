//! `object_lifetimes`: the destructors of the animated world objects, called through the
//! v-table slot `+8` (`(this, flags)`, `this` adjusted) by `WorldObj_KillRestorable` and the
//! delete paths (`docs/plans/single-loop.md`, cluster n10, list `list-n10-object-lifetimes`):
//! `AnimObject_BaseDtor` (0x34dba8), `ModObj_dtor` (0x3553c0), `SyncProcess_dtor` (0x354920) and
//! `WorldObj_dtor` (0x34fbf0).
//!
//! They chain, each setting the v-table word of its own class first and then running the base
//! class's destructor with the same `(this, flags)`:
//!
//! ```text
//! AnimObject_BaseDtor -> ModObj_dtor (this + 0x14, 0) -> WorldObj_dtor -> SyncProcess_dtor
//!                                                          -> TypedProcess_dtor (guest, 0x354808)
//! ```
//!
//! Guest layouts stay where register-level code still reads them (named offsets below); the
//! bodies are typed functions over the guest words: no frame, no saved registers, no cycle
//! charges. `this` and `flags` are whole 64-bit registers: a pointer's upper half and the flag
//! bits above bit 0 are handed on unchanged (`flags & 1` is the only bit tested: delete `this`
//! after the destructor). Every word of the object is read when it is needed, after the calls
//! before it (a destructor can change them); the callees are still called by address.
//!
//! The callees take only what the typed bodies pass. The old bodies also left stale `a1`..`a3`
//! and `t0`.. in them (`a2` = the node in `WorldObj_dtor`, the caller's `a2`/`a3` in the
//! others); the typed bodies pass zeros. The proof (`tools/argreads.py`, with the three indirect
//! calls resolved through the v-table words dumped from `SLUS_207.72`):
//!
//! | callee | passed | `a2`, `a3`, `t0`..`t3` |
//! |---|---|---|
//! | `TypedProcess_dtor` 0x354808 -> `GameProcess_dtor` 0x3546c8 | `(this, flags)` | not read |
//! | `WorldObj_UnlinkInstance` 0x34fc80 | `(this, node)` | not read |
//! | `ModObj_v49` 0x3567e0 | `(this, flags)`, only `a0` is read | not read; its `jalr` at 0x352bac (in `ModifierBlock_GetTransformBounds`) is slot 12 (+0x60) of the seven root-transform v-tables (0x360b80, 0x361b58, 0x361be0, 0x361d18, 0x361ad8, 0x361a28, 0x361910) |
//! | `ModifierBlock_dtor` 0x352ae8 | `(block, 3)` | not read; its `jalr` at 0x3530f8 (`ModifierBlock_FreeTransform`, `a1 = 3` set there) is slot 1 (+8) of the eight root-transform v-tables (0x360b00, 0x361b18, 0x35a250, 0x361c78, 0x361aa8, 0x3619e0, 0x361988, 0x3618c8) |
//! | `EA_MemFree` 0x317e98, `__builtin_delete` 0x317e50 | `(block)` | not read (`ssx3-game-mem`) |
//! | item destructor, slot 1 of the item v-tables 0x490ad0 / 0x490af0: `IntersectInfo_dtor_2` 0x361290, `IntersectInfo_dtor` 0x3611d8 | `(item + adjustment, 0)` | not read |
//!
//! Not reproduced on purpose: cycle charges, the event check in the item loop, the `mult` side
//! effect on `LO`/`HI`, the stack frames and saved registers, the stale argument registers above,
//! and the void functions' `v0` (the last callee's).

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::mod_state::block_of;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{node_instance, read_anim_node};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `TypedProcess_dtor(this, flags)`: the base class of `SyncProcess` (the process list, the
/// delete).
const TYPED_PROCESS_DTOR: u32 = 0x0035_4808;
/// `SyncProcess_dtor(this, flags)`.
const SYNC_PROCESS_DTOR: u32 = 0x0035_4920;
/// `WorldObj_UnlinkInstance(this, node)`: clears the node's back reference when it is `this`.
const WORLD_OBJ_UNLINK_INSTANCE: u32 = 0x0034_fc80;
/// `WorldObj_dtor(this, flags)`.
const WORLD_OBJ_DTOR: u32 = 0x0034_fbf0;
/// `ModObj_v49(this)`: the modifier object's release hook, run first by `ModObj_dtor`.
const MOD_OBJ_V49: u32 = 0x0035_67e0;
/// `ModObj_dtor(this, flags)`.
const MOD_OBJ_DTOR: u32 = 0x0035_53c0;
/// `ModifierBlock_dtor(block, flags)`.
const MODIFIER_BLOCK_DTOR: u32 = 0x0035_2ae8;
/// `EA_MemFree(block)` and `__builtin_delete(block)` (native, `ssx3-game-mem`): the block is the
/// whole 64-bit register.
const EA_MEM_FREE: u32 = 0x0031_7e98;
const BUILTIN_DELETE: u32 = 0x0031_7e50;

// --- Guest layouts. ----------------------------------------------------------------------------

/// The v-table word every class of the chain sets at `+0xc` (`+0x20` in `AnimObject`), and the
/// words stored there.
const OBJ_VTABLE: u32 = 0xc;
const WORLD_OBJ_VTABLE: u32 = 0x0049_1c80;
const SYNC_PROCESS_VTABLE: u32 = 0x0049_1e00;
const MOD_OBJ_VTABLE: u32 = 0x0049_1028;
const ANIM_OBJECT_VTABLE: u32 = 0x0049_0cc8;
/// `WorldObj`: its node reference (an instance node) and the node's flags.
#[cfg(test)]
const WORLD_NODE_REF: u32 = 0x18;
const NODE_FLAGS: u32 = 0x8;
/// The flags the node keeps of its low half (`& 0xffff0300`) and the bit set last.
const KEEP_FLAGS: u32 = 0xffff_0300;
const KILLED_FLAG: u32 = 0x2;
/// The delete flags the modifier block's destructor takes (destruct and free).
const DESTRUCT_AND_FREE: u64 = 3;
/// `AnimObject`: the embedded `ModObj` base, the v-table word, the cache block, the item array
/// and the buffer.
const ANIM_MODOBJ: u32 = 0x14;
const ANIM_VTABLE: u32 = 0x20;
#[cfg(test)]
const ANIM_CACHE: u32 = 0x44;
#[cfg(test)]
const ANIM_ITEMS: u32 = 0x48;
#[cfg(test)]
const ANIM_BUF: u32 = 0x4c;
/// The item array (`IntersectInfo[]`): a count word 0x10 before the first item, items of 0xd0
/// bytes, each with its v-table at +0x84; the v-table's destructor slot (`+8` the `this`
/// adjustment halfword, `+0xc` the method).
const ITEMS_HEADER: u32 = 0x10;
const ITEM_SIZE: u32 = 0xd0;
const ITEM_VTABLE: u32 = 0x84;
const DESTRUCTOR_SLOT: u32 = 0x8;

fn at(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call the guest function at `f` with the whole 64-bit registers `a0`..`a3`; its whole `v0`.
fn call64(c: &mut Cpu, f: u32, args: [u64; 4]) -> R<u64> {
    for (reg, v) in [A0, A1, A2, A3].into_iter().zip(args) {
        c.g[reg][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run the destructor of the item at `item` through its v-table (`(item + adjustment, 0)`).
fn destruct_item(c: &mut Cpu, item: u32) -> R<()> {
    let vtable = rd32(c, at(item, ITEM_VTABLE));
    let adjust = c.lh(at(vtable, DESTRUCTOR_SLOT)) as u32;
    let method = rd32(c, at(vtable, DESTRUCTOR_SLOT + 4));
    call64(c, method, [sx(at(item, adjust)), 0, 0, 0])?;
    Ok(())
}

// --- The destructors. --------------------------------------------------------------------------

/// `AnimObject_BaseDtor(this, flags)`: set the v-table; free the cache block if there is one;
/// destruct the item array's items from the last to the first, each through its v-table, and
/// free the array block (the count word at `items - 0x10` times 0xd0, in 32 bits, is the array's
/// size); free the buffer if there is one; destruct the embedded `ModObj` base; with `flags & 1`
/// delete `this`.
///
/// The item loop stops when the object's array word equals the item just destructed (the word is
/// read after every destructor: it can change, and the array is freed through its value after
/// the loop); a count of zero (or a multiple of 2^28 of items, whose size is zero in 32 bits)
/// runs no destructor.
pub fn anim_object_base_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let this32 = this as u32;
    wr32(c, at(this32, ANIM_VTABLE), ANIM_OBJECT_VTABLE);
    let cache = read_anim_node(c, this32, |n| n.anim_mats);
    if cache != 0 {
        call64(c, EA_MEM_FREE, [sx(cache), 0, 0, 0])?;
    }
    let items = read_anim_node(c, this32, |n| n.anim_frames);
    if items != 0 {
        let count = rd32(c, items.wrapping_sub(ITEMS_HEADER));
        let end = items.wrapping_add(count.wrapping_mul(ITEM_SIZE));
        if items != end {
            let mut item = end.wrapping_sub(ITEM_SIZE);
            loop {
                destruct_item(c, item)?;
                if read_anim_node(c, this32, |n| n.anim_frames) == item {
                    break;
                }
                item = item.wrapping_sub(ITEM_SIZE);
            }
        }
        let items = read_anim_node(c, this32, |n| n.anim_frames);
        call64(
            c,
            EA_MEM_FREE,
            [sx(items.wrapping_sub(ITEMS_HEADER)), 0, 0, 0],
        )?;
    }
    let buf = read_anim_node(c, this32, |n| n.mesh_velocity);
    if buf != 0 {
        call64(c, EA_MEM_FREE, [sx(buf), 0, 0, 0])?;
    }
    call64(c, MOD_OBJ_DTOR, [sx(at(this32, ANIM_MODOBJ)), 0, 0, 0])?;
    if flags & 1 != 0 {
        call64(c, BUILTIN_DELETE, [this, 0, 0, 0])?;
    }
    Ok(())
}

/// `ModObj_dtor(this, flags)`: set the v-table, run the release hook `ModObj_v49`, destruct and
/// free the modifier block if there is one (the word is read after the hook), then the
/// `WorldObj` base with the same `(this, flags)`.
pub fn mod_obj_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let this32 = this as u32;
    wr32(c, at(this32, OBJ_VTABLE), MOD_OBJ_VTABLE);
    call64(c, MOD_OBJ_V49, [this, flags, 0, 0])?;
    let block = block_of(c, this32) as u32;
    if block != 0 {
        call64(c, MODIFIER_BLOCK_DTOR, [sx(block), DESTRUCT_AND_FREE, 0, 0])?;
    }
    call64(c, WORLD_OBJ_DTOR, [this, flags, 0, 0])?;
    Ok(())
}

/// `SyncProcess_dtor(this, flags)`: set the v-table and run the `TypedProcess` base with the
/// same `(this, flags)`.
pub fn sync_process_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    wr32(c, at(this as u32, OBJ_VTABLE), SYNC_PROCESS_VTABLE);
    call64(c, TYPED_PROCESS_DTOR, [this, flags, 0, 0])?;
    Ok(())
}

/// `WorldObj_dtor(this, flags)`: set the v-table, unlink the instance node (`this`, the node the
/// object references), then in the node's flags (the node is read from `this` afresh each time:
/// the stores can reach the node reference): keep the bits `& 0xffff0300`, copy the high half
/// (arithmetic) into the low half, set bit 1; then the `SyncProcess` base with the same
/// `(this, flags)`.
pub fn world_obj_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let this32 = this as u32;
    wr32(c, at(this32, OBJ_VTABLE), WORLD_OBJ_VTABLE);
    let node = node_instance(c, this32);
    call64(c, WORLD_OBJ_UNLINK_INSTANCE, [this, sx(node), 0, 0])?;
    let node = node_instance(c, this32);
    let node_flags = rd32(c, at(node, NODE_FLAGS));
    wr32(c, at(node, NODE_FLAGS), node_flags & KEEP_FLAGS);
    let node = node_instance(c, this32);
    let node_flags = rd32(c, at(node, NODE_FLAGS));
    wr32(
        c,
        at(node, NODE_FLAGS),
        node_flags | ((node_flags as i32) >> 16) as u32,
    );
    let node = node_instance(c, this32);
    let node_flags = rd32(c, at(node, NODE_FLAGS));
    wr32(c, at(node, NODE_FLAGS), node_flags | KILLED_FLAG);
    call64(c, SYNC_PROCESS_DTOR, [this, flags, 0, 0])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_anim_object_base_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_object_base_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_mod_obj_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_sync_process_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sync_process_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_world_obj_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0034_dba8, a_anim_object_base_dtor, "AnimObject_BaseDtor"),
    (0x0035_53c0, a_mod_obj_dtor, "ModObj_dtor"),
    (0x0035_4920, a_sync_process_dtor, "SyncProcess_dtor"),
    (0x0034_fbf0, a_world_obj_dtor, "WorldObj_dtor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, elf_image, fill};
    use crate::difftest::{maybe_stale, store32};
    use crate::mod_state::ModPart;

    /// The typed words as the guest lays them out.
    const MOD_BLOCK: u32 = 0x1c;

    // The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x8300;
    const MAGIC: u32 = 0x5e0a_0030;
    const STACK: u32 = crate::difftest::SP;
    // The call counter, the call index the fakes unwind at (none: all ones), the mutation word,
    // the item destructor counter, the word the wrappers store the outcome in, and the journal:
    // one 0x40-byte slot per fake call (a tag, the whole registers the callee reads at +0x08,
    // and up to three words the effect saw at +0x20).
    const COUNTER: u32 = DATA + 0x1_0000;
    const UNWIND_AT: u32 = DATA + 0x1_0004;
    const MUTATE: u32 = DATA + 0x1_0008;
    const ITEM_COUNTER: u32 = DATA + 0x1_0010;
    const RESULT: u32 = DATA + 0x1_0100;
    const JOURNAL: u32 = DATA + 0x1_0400;

    // The fixtures (all 16-aligned). `SINK` is where the world object's aliasing node reference
    // lands (see `world_fixture`); the object `THIS` is the same address in every test.
    const SINK: u32 = DATA + 0x2_0000;
    const ITEM_VTS: [u32; 2] = [DATA + 0x2_2000, DATA + 0x2_2100];
    const THIS: u32 = DATA + 0x2_4000;
    const NODES: [u32; 2] = [DATA + 0x2_4200, DATA + 0x2_4300];
    // Blocks, caches and buffers are only passed on: the fakes never read them.
    const BLOCKS: [u32; 2] = [DATA + 0x2_4400, DATA + 0x2_4500];
    const CACHE: u32 = DATA + 0x2_5000;
    const BUFS: [u32; 2] = [DATA + 0x2_5100, DATA + 0x2_5200];
    // Two item arrays with valid items (a v-table each) two slots below the first and up to
    // four above it, the count word 0x10 before the first item.
    const ITEMS_A: u32 = DATA + 0x3_0400;
    const ITEMS_B: u32 = DATA + 0x3_1000;
    // The item v-tables of the game, whose destructor slots (adjustment 0) the fixtures also use.
    const REAL_ITEM_VTS: [u32; 2] = [0x0049_0ad0, 0x0049_0af0];
    // The item destructors the custom v-tables point at (the fakes' slots).
    const ITEM_DTORS: [u32; 2] = [0x0036_11d8, 0x0036_1290];
    // The `this` adjustments the item v-tables' slots take, as halfwords.
    const ADJUSTMENTS: [u32; 6] = [0, 4, 0x10, 0xfff8, 0x7ffc, 0x8000];
    // The delete flags: bit 0 set and clear, with the other bits and the upper half set.
    const FLAGS: [u64; 12] = [
        0,
        1,
        2,
        3,
        0x1_0000_0001,
        0x1_0000_0000,
        !0,
        0xffff_ffff_0000_0000,
        0x8000_0001,
        0xffff_ffff_8000_0001,
        0x1234_5678_9abc_def1,
        0x1234_5678_9abc_def0,
    ];
    // Item counts: none, a few, and counts that wrap in 32 bits (`count * 0xd0`: a multiple of
    // 2^28 is zero items, 2^28 * k + n is n).
    const COUNTS_A: [u32; 12] = [
        0,
        1,
        2,
        3,
        4,
        4,
        0x1000_0000,
        0x1000_0001,
        0x1000_0003,
        0x2000_0002,
        0xf000_0001,
        0x4000_0004,
    ];
    const COUNTS_B: [u32; 4] = [0, 1, 2, 3];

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
    // upper half (the bodies use the low word of a pointer argument or hand it on whole).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 4 {
            0 => (r.next_u32() as u64) << 32 | v as u64,
            _ => sx(v),
        }
    }

    // The flags: mostly one of the list, sometimes a random whole register.
    fn pick_flags(r: &mut Rng) -> u64 {
        match r.next_u32() % 8 {
            0 => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
            _ => pick64(r, &FLAGS),
        }
    }

    // The integer argument registers `a0`.., whole 64-bit.
    fn args64(c: &mut Cpu, a: &[u64]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = *v;
        }
    }

    // The v-table slot `slot` of `vt`: a random `this` adjustment halfword (with a random upper
    // half) and a method.
    fn put_slot(c: &mut Cpu, r: &mut Rng, vt: u32, slot: u32, methods: &[u32]) {
        let adjustment = pick(r, &ADJUSTMENTS);
        let padding = r.next_u32() << 16;
        put32(c, vt + slot, adjustment | padding);
        let method = pick(r, methods);
        put32(c, vt + slot + 4, method);
    }

    // --- The fake callees. -----------------------------------------------------------------------

    // Open the journal slot of this call (the tag and the whole registers the callee reads); the
    // call number.
    fn journal(c: &mut Cpu, tag: u64, regs: &[usize]) -> u32 {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n + 1);
        let slot = JOURNAL + 0x40 * (n % 32);
        put64(c, slot, tag);
        for (i, r) in regs.iter().enumerate() {
            let v = c.g[*r][0];
            put64(c, slot + 8 + 8 * i as u32, v);
        }
        n
    }

    // Word `i` (0..3) the effect of call `n` saw: the object's words at the time of the call.
    fn extra(c: &mut Cpu, n: u32, i: u32, v: u32) {
        put64(c, JOURNAL + 0x40 * (n % 32) + 0x20 + 8 * i, v as u64);
    }

    // Return, or unwind when this is the call the fixture picked.
    fn finish(c: &mut Cpu, n: u32) {
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
    }

    fn effect_none(_: &mut Cpu, _: u32) {}

    // `TypedProcess_dtor`: the v-table word the object has at the call.
    fn effect_typed_process(c: &mut Cpu, n: u32) {
        let this = c.g[A0][0] as u32;
        let vtable = get32(c, at(this, OBJ_VTABLE));
        extra(c, n, 0, vtable);
    }

    // `WorldObj_UnlinkInstance(this, node)`: the v-table word at the call and the real effect
    // (the node's back reference, if it is `this`, is cleared); the mutation word's bit 0 makes
    // the call rewire the object's node reference (read afresh after the call).
    fn effect_unlink(c: &mut Cpu, n: u32) {
        let (this, node) = (c.g[A0][0], c.g[A1][0]);
        let vtable = get32(c, at(THIS, OBJ_VTABLE));
        extra(c, n, 0, vtable);
        if node != 0 && sx(get32(c, at(node as u32, 0xc))) == this {
            put32(c, at(node as u32, 0xc), 0);
        }
        if get32(c, MUTATE) & 1 != 0 {
            put32(c, at(THIS, WORLD_NODE_REF), NODES[1]);
        }
    }

    // `SyncProcess_dtor` called by the world object's destructor: the v-table word, the node
    // reference and the node's flags at the call (the three flag steps are done by then).
    fn effect_sync(c: &mut Cpu, n: u32) {
        let vtable = get32(c, at(THIS, OBJ_VTABLE));
        let node = get32(c, at(THIS, WORLD_NODE_REF));
        let node_flags = get32(c, at(node, NODE_FLAGS));
        extra(c, n, 0, vtable);
        extra(c, n, 1, node);
        extra(c, n, 2, node_flags);
    }

    // `ModObj_v49`: the v-table word at the call; the mutation word's bits 0..1 change the
    // modifier block word (the block is read afresh after the hook).
    fn effect_v49(c: &mut Cpu, n: u32) {
        let vtable = get32(c, at(THIS, OBJ_VTABLE));
        extra(c, n, 0, vtable);
        match get32(c, MUTATE) & 3 {
            1 => store32(c, at(THIS, MOD_BLOCK), BLOCKS[1]),
            2 => store32(c, at(THIS, MOD_BLOCK), 0),
            3 => store32(c, at(THIS, MOD_BLOCK), 0xffff_fff0),
            _ => {}
        }
    }

    // The animated object's v-table word, array word and buffer word at the time of a call.
    fn anim_snapshot(c: &mut Cpu, n: u32) {
        let vtable = get32(c, at(THIS, ANIM_VTABLE));
        let items = get32(c, at(THIS, ANIM_ITEMS));
        let buf = get32(c, at(THIS, ANIM_BUF));
        extra(c, n, 0, vtable);
        extra(c, n, 1, items);
        extra(c, n, 2, buf);
    }

    // `EA_MemFree`, with the mutation word's low bits (bit 3 picks the new buffer): 1, freeing
    // the cache swaps in the other item array (read afresh after the cache); 2, freeing an item
    // array changes the buffer (read after it); 3, freeing the cache changes the buffer.
    fn effect_mem_free(c: &mut Cpu, n: u32) {
        anim_snapshot(c, n);
        let a0 = c.g[A0][0] as u32;
        let m = get32(c, MUTATE);
        let buf = if m & 8 != 0 { 0 } else { BUFS[1] };
        match m & 7 {
            1 if a0 == CACHE => put32(c, at(THIS, ANIM_ITEMS), ITEMS_B),
            2 if a0 == ITEMS_A - ITEMS_HEADER || a0 == ITEMS_B - ITEMS_HEADER => {
                put32(c, at(THIS, ANIM_BUF), buf)
            }
            3 if a0 == CACHE => put32(c, at(THIS, ANIM_BUF), buf),
            _ => {}
        }
    }

    // The item at `a0` (the destructor's `this`, adjusted by its v-table's halfword).
    fn item_of(c: &mut Cpu, a0: u32) -> Option<u32> {
        let vts = [ITEM_VTS[0], ITEM_VTS[1], REAL_ITEM_VTS[0], REAL_ITEM_VTS[1]];
        vts.into_iter().find_map(|vt| {
            let adjust = get32(c, at(vt, DESTRUCTOR_SLOT)) as u16 as i16 as i32 as u32;
            let item = a0.wrapping_sub(adjust);
            (get32(c, at(item, ITEM_VTABLE)) == vt).then_some(item)
        })
    }

    // The item destructors. With the mutation word's low bits 4 or 5 and the item call
    // `(m >> 8) & 3`, the call changes the object's array word: to the item being destructed (the
    // loop ends there) or to the item below it (one more destructor, then the loop ends).
    fn effect_item(c: &mut Cpu, n: u32) {
        anim_snapshot(c, n);
        let a0 = c.g[A0][0] as u32;
        let k = get32(c, ITEM_COUNTER);
        put32(c, ITEM_COUNTER, k + 1);
        let m = get32(c, MUTATE);
        if k != (m >> 8) & 3 {
            return;
        }
        let Some(item) = item_of(c, a0) else {
            return;
        };
        match m & 7 {
            4 => put32(c, at(THIS, ANIM_ITEMS), item),
            5 => put32(c, at(THIS, ANIM_ITEMS), item.wrapping_sub(ITEM_SIZE)),
            _ => {}
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $tag:literal [$($reg:expr),*] $effect:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let n = journal(c, $tag, &[$($reg),*]);
                    let effect: fn(&mut Cpu, u32) = $effect;
                    effect(c, n);
                    finish(c, n);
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

    // Each fake journals the registers its real callee reads (the proof is in the module doc):
    // `EA_MemFree` and `__builtin_delete` take `a0` only, `ModObj_v49` reads `a0` only and gets
    // `a1` as the old body passed it (so it is journaled), the item destructors and the others
    // `(a0, a1)`.
    gated_fakes! {
        fake_unlink s11 OVERRIDE_0034FC80 f_0034fc80__generated 1 [A0, A1] effect_unlink;
        fake_typed_process_dtor s11 OVERRIDE_00354808 f_00354808__generated 2 [A0, A1] effect_typed_process;
        fake_sync_process_dtor s11 OVERRIDE_00354920 f_00354920__generated 3 [A0, A1] effect_sync;
        fake_world_obj_dtor s11 OVERRIDE_0034FBF0 f_0034fbf0__generated 4 [A0, A1] effect_none;
        fake_mod_obj_v49 s11 OVERRIDE_003567E0 f_003567e0__generated 5 [A0, A1] effect_v49;
        fake_modifier_block_dtor s11 OVERRIDE_00352AE8 f_00352ae8__generated 6 [A0, A1] effect_none;
        fake_mod_obj_dtor s11 OVERRIDE_003553C0 f_003553c0__generated 7 [A0, A1] anim_snapshot;
        fake_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated 8 [A0] effect_mem_free;
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated 9 [A0] anim_snapshot;
        fake_item_dtor s12 OVERRIDE_003611D8 f_003611d8__generated 10 [A0, A1] effect_item;
        fake_item_dtor_2 s12 OVERRIDE_00361290 f_00361290__generated 11 [A0, A1] effect_item;
    }

    // --- The machine. ----------------------------------------------------------------------------

    // The world the bodies run in: the counters, the mutation word, the journal and the stack
    // window zeroed; on one seed in seven the call numbered `(seed / 7) % calls` unwinds (`calls`:
    // the most calls the function makes; none if zero).
    fn world(c: &mut Cpu, r: &mut Rng, seed: u32, calls: u32) {
        put32(c, COUNTER, 0);
        put32(c, ITEM_COUNTER, 0);
        put32(c, MUTATE, r.next_u32());
        let unwind = if calls > 0 && seed % 7 == 6 {
            (seed / 7) % calls
        } else {
            !0
        };
        put32(c, UNWIND_AT, unwind);
        for off in (0..0x800).step_by(4) {
            put32(c, JOURNAL + off, 0);
        }
        for off in (0..0x400).step_by(4) {
            put32(c, STACK - 0x400 + off, 0);
        }
    }

    // A scrambled machine at `entry`, the fakes armed, the game's image loaded (the item
    // v-tables), the world set up, then `fix`.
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
                world(c, &mut r, seed, calls);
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

    // --- SyncProcess_dtor. -----------------------------------------------------------------------

    wrapped!(old_sync_process_dtor, ssx3_ee::s11::f_00354920__generated);
    wrapped!(typed_sync_process_dtor, a_sync_process_dtor);

    // Branches: none (a straight line: the v-table store and the call), so the data: `this` a
    // canonical pointer or one with a random upper half (the store uses the low word, the call
    // the whole register), the flags with bit 0 set and clear and the upper half set (handed on
    // whole in `a1`); the callee sees the v-table word already stored (journaled); the callee
    // unwinds on one seed in seven (no return to `ra`, the stack and return registers not
    // restored).
    #[test]
    fn sync_process_dtor_boundary() {
        run(
            old_sync_process_dtor,
            typed_sync_process_dtor,
            0x0035_4920,
            300,
            1,
            &|c, r| {
                fill(c, r, THIS, 0x10);
                let this = junk(r, THIS);
                let flags = pick_flags(r);
                args64(c, &[this, flags]);
            },
        );
    }

    // --- WorldObj_dtor. --------------------------------------------------------------------------

    wrapped!(old_world_obj_dtor, ssx3_ee::s11::f_0034fbf0__generated);
    wrapped!(typed_world_obj_dtor, a_world_obj_dtor);

    // The object, its nodes and the sink; the node reference is, in turn, a node, null, or
    // `this + 0x10`: the node's flags word is then the node reference itself, the first store
    // changes the reference (`& 0xffff0300` of 0x824010 is 0x820000, in `SINK`), and only the
    // loads that read the reference afresh follow it there. The node's back reference
    // (`node + 0xc`) is `this` on half of the seeds (the unlink then clears it).
    fn world_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, THIS, 0x10);
        fill(c, r, SINK, 0x40);
        for node in NODES {
            fill(c, r, node, 0x10);
        }
        let node = match r.next_u32() % 8 {
            0 => THIS + 0x10,
            1 => 0,
            _ => pick(r, &NODES),
        };
        put32(c, THIS + WORLD_NODE_REF, node);
        for back in [node, NODES[0], NODES[1]] {
            if back != 0 && r.next_u32() % 2 == 0 {
                put32(c, back + 0xc, THIS);
            }
        }
    }

    // Branches: the node reference a node, null (the unlink gets `a1 = 0`; the flags words are
    // those of address 8), or `this + 0x10` (aliasing: the three flag steps follow the reference
    // each time it moves); the node's back reference `this` (cleared by the unlink) or not, and
    // with `this` a pointer with a random upper half, never equal (the whole register is
    // compared); the unlink call rewiring the node reference (the node read afresh after it);
    // the node's flags with the high half set and clear (the arithmetic shift copies the sign
    // into the low half) and with bits 8 and 9; the delete flags handed to the base destructor
    // whole; the v-table word stored first (journaled in both calls); one seed in seven unwinds in
    // the unlink or in the base destructor.
    #[test]
    fn world_obj_dtor_boundary() {
        run(
            old_world_obj_dtor,
            typed_world_obj_dtor,
            0x0034_fbf0,
            300,
            2,
            &|c, r| {
                world_fixture(c, r);
                let this = junk(r, THIS);
                let flags = pick_flags(r);
                args64(c, &[this, flags]);
            },
        );
    }

    // --- ModObj_dtor. ----------------------------------------------------------------------------

    wrapped!(old_mod_obj_dtor, ssx3_ee::s11::f_003553c0__generated);
    wrapped!(typed_mod_obj_dtor, a_mod_obj_dtor);

    // Branches: the modifier block null or not (a block pointer with the sign bit set is passed
    // sign-extended), swapped by the release hook to another block, null or a negative word (the
    // block is read after the hook); the hook and the base destructor get `this` whole and the
    // flags whole (random upper halves and bit 0 set or clear: the flags are handed on, never
    // tested here); the block's destructor gets `a1 = 3`; the v-table word stored before the
    // hook; one seed in seven unwinds at the hook, the block's destructor or the base destructor.
    #[test]
    fn mod_obj_dtor_boundary() {
        run(
            old_mod_obj_dtor,
            typed_mod_obj_dtor,
            0x0035_53c0,
            300,
            3,
            &|c, r| {
                fill(c, r, THIS, 0x10);
                let block = pick(
                    r,
                    &[0, 0, BLOCKS[0], BLOCKS[1], 0x8000_1234, 0xffff_fff0, 1],
                );
                put32(c, THIS + MOD_BLOCK, block);
                let this = junk(r, THIS);
                let flags = pick_flags(r);
                args64(c, &[this, flags]);
                maybe_stale::<ModPart>(c, r, THIS);
            },
        );
    }

    // --- AnimObject_BaseDtor. --------------------------------------------------------------------

    wrapped!(
        old_anim_object_base_dtor,
        ssx3_ee::s11::f_0034dba8__generated
    );
    wrapped!(typed_anim_object_base_dtor, a_anim_object_base_dtor);

    // The object with its cache, item array and buffer, two item arrays (the item array a
    // destructor can swap in) whose slots -2..3 each have one of four item v-tables (two with
    // random `this` adjustments, the game's own two with adjustment 0) and a count.
    fn anim_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, THIS, 0x40);
        for vt in ITEM_VTS {
            fill(c, r, vt, 0x10);
            put_slot(c, r, vt, DESTRUCTOR_SLOT, &ITEM_DTORS);
        }
        let vts = [ITEM_VTS[0], ITEM_VTS[1], REAL_ITEM_VTS[0], REAL_ITEM_VTS[1]];
        let counts = [pick(r, &COUNTS_A), pick(r, &COUNTS_B)];
        for (array, count) in [ITEMS_A, ITEMS_B].into_iter().zip(counts) {
            fill(c, r, array - 0x1a0, 320);
            for k in 0..6 {
                let slot = array - 0x1a0 + k * ITEM_SIZE;
                let vt = pick(r, &vts);
                put32(c, slot + ITEM_VTABLE, vt);
            }
            put32(c, array - ITEMS_HEADER, count);
        }
        let cache = pick(r, &[0, CACHE, CACHE, 0x8000_1234, 0xffff_ff00]);
        let items = pick(r, &[0, ITEMS_A, ITEMS_A, ITEMS_A, ITEMS_A]);
        let buf = pick(r, &[0, BUFS[0], BUFS[0], 0x8000_4321]);
        put32(c, THIS + ANIM_CACHE, cache);
        put32(c, THIS + ANIM_ITEMS, items);
        put32(c, THIS + ANIM_BUF, buf);
    }

    // Branches: the cache block null, a pointer or a negative word (freed with the sign-extended
    // word); the item array null, or an array whose count is zero, one to four, or wraps in
    // 32 bits (`count * 0xd0`: zero items for a multiple of 2^28, `n` items for 2^28 * k + n);
    // the items destructed from the last to the first, each through its v-table (the game's two
    // item v-tables and two with `this` adjustments of 0, 4, 0x10, -8, 0x7ffc and -0x8000 and
    // random upper halves; the method the real `IntersectInfo` destructor, called with
    // `a1 = 0`); the array block freed at the array word read after the loop; the buffer null
    // or not (read after the array); the embedded `ModObj` base destructed with `this + 0x14`
    // sign-extended (a pointer with a random upper half) and `a1 = 0`; `this` deleted whole
    // exactly when bit 0 of the flags is set (random upper bits and flags with the high half
    // set). Mutations (the mutation word): freeing the cache swaps in the other array, freeing an
    // array block or the cache changes the buffer, an item destructor sets the array word to its
    // own item (the loop ends early) or to the item below (one more destructor); the v-table
    // word, the array word and the buffer word at each call are journaled; one seed in seven
    // unwinds at one of the up to nine calls.
    #[test]
    fn anim_object_base_dtor_boundary() {
        run(
            old_anim_object_base_dtor,
            typed_anim_object_base_dtor,
            0x0034_dba8,
            600,
            9,
            &|c, r| {
                anim_fixture(c, r);
                let this = junk(r, THIS);
                let flags = pick_flags(r);
                args64(c, &[this, flags]);
            },
        );
    }
}
