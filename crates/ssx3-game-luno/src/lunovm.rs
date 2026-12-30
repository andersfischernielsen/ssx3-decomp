//! The Luno script VM (`src/luno/lunovm.cpp`), native (`docs/plans/single-loop.md`, cluster n6,
//! list `list-n6-luno-1`): the table (`cLunoTable`) constructor, allocator, assignment, set and
//! destructors, the value (`cLunoVar`) destructor, stream readers and writers, the VM entry
//! (`LunoVM_Call`) and the bytecode interpreter (`LunoVM_Execute`).
//!
//! Every function is a typed Rust function over guest memory; the `a_*` functions are the thin
//! register adapters of [`TYPED`]. The script values stay in guest RAM where the register-level
//! code still reads them: a `cLunoVar` is 12 bytes `{word0, word1, type}` (types: 0 nil, 1 int,
//! 2 float, 3 id, 4 counted table reference, 5 function pair `{code, index}`), a table is
//! `{.., refcount @8, modulus @0xc, nodes @0x10}` with 0x20-byte nodes `{key, value @0xc,
//! next @0x18, vtable @0x1c}` behind a count word, a stream is a gcc 2.9x object whose vtable
//! slots 1 (write) and 2 (read) are `{delta, fn}`.
//!
//! Calls into code that is still register-level, and the functions of this unit that call each
//! other, stay `gcall`/`gvcall`s by address (so the call logs match the old bodies'). The
//! temporaries the old bodies kept in their stack frames whose address a callee takes (the
//! interpreter's result temporary, the `cLunoVM` object, the for-loop sum, the stream's read and
//! write buffers, the temporary values) are guest memory lent below `sp` (`scratch::lend`) for
//! the duration of those calls; what a callee fills is read back once into a Rust value.
//!
//! Floats: the interpreter's float arithmetic and comparisons go through [`FpuF32`] (PS2
//! rounding, `c.lt.s` order), int/float conversions through `from_i32`/`to_i32`. Integer
//! arithmetic is 32-bit (`div` as the hardware answers, including a zero divisor).
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! register garbage (the values the old bodies left in argument registers a callee does not
//! use, the stale words of their temporaries).

use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use crate::waits::{At, pass};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::{Bus, Cpu, GuestObject, Time};
use ssx3_game_base::icall::{self, Args, Done, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

/// `LunoVM_ReturnZero`.
const RETURN_ZERO: u32 = 0x0022_24a0;
/// `LunoVM_CallWithArg(vm, func, self, arg, result)`.
const CALL_WITH_ARG: u32 = 0x0022_2648;
/// `LunoVM_Execute`.
const EXECUTE: u32 = 0x0022_27d0;
/// `LunoVMRegister_AsInt(value)`.
const AS_INT: u32 = 0x0022_6610;
/// `LunoVMRegister_AsFloat(value)`.
const AS_FLOAT: u32 = 0x0022_6618;
/// `LunoVMRegister_AsId(value)`.
const AS_ID: u32 = 0x0022_6620;

// --- Guest data. -------------------------------------------------------------------------------

/// `gLunoNil`, a nil `cLunoVar`.
const NIL: u32 = 0x004c_9098;
/// `gLunoCFunctions`: the C functions of op 33.
const C_FUNCTIONS: u32 = 0x0044_1f38;
/// The vtable word of a table node (`cLunoTableEntry`).
const NODE_VTABLE: u32 = 0x0047_9890;
/// Allocation names.
const NAME_CALL: u32 = 0x0047_9780;
const NAME_ARGS: u32 = 0x0047_9790;
const NAME_NEW_TABLE: u32 = 0x0047_97a0;
const NAME_TABLE: u32 = 0x0047_9860;
const NAME_NODES: u32 = 0x0047_9870;
const NAME_NODE: u32 = 0x0047_9880;
/// Allocation flags.
const FLAGS_A: u32 = 0xa000_0000;
const FLAGS_2: u32 = 0x2000_0000;

// Value (`cLunoVar`) fields and types.
const V_TYPE: u32 = 8;
const V_SIZE: u32 = 12;
const T_NIL: u32 = 0;
const T_INT: u32 = 1;
const T_FLOAT: u32 = 2;
const T_ID: u32 = 3;
const T_TABLE: u32 = 4;
const T_FUNC: u32 = 5;

// Table fields.
const TB_REFCOUNT: u32 = 0x8;
const TB_MODULUS: u32 = 0xc;
const TB_NODES: u32 = 0x10;

// Table node fields.
const ND_VALUE: u32 = 0xc;
const ND_VALUE_TYPE: u32 = 0x14;
const ND_NEXT: u32 = 0x18;
const ND_VTABLE: u32 = 0x1c;
const ND_SIZE: u32 = 0x20;

/// Stream vtable slots: write (`{delta @8, fn @0xc}`) and read (`{delta @0x10, fn @0x14}`).
const SLOT_WRITE: u32 = 1;
const SLOT_READ: u32 = 2;
/// A node's (and entry's) destructor slot.
const SLOT_DTOR: u32 = 1;

/// The guest size of a table object (`cLunoTableData`, tag "LunoTable").
pub const TABLE_SIZE: u32 = 0x14;

/// `cLunoTableData` as typed state (`docs/plans/typed-state.md`): the shared hash table a counted
/// reference (`cLunoTableRef`, the word0 of a type-4 value) points at. The guest block (0x14
/// bytes, tag "LunoTable") is the handle; its old layout is this type's [`GuestObject`] view.
/// The two words at `+0` are the base state the replay stream reads and writes whole (kept raw;
/// [`table_write`] and [`table_read`] release the object around those stream calls so the
/// stream sees the guest bytes). The node array (`nodes`, tag "TableData") stays guest memory:
/// the interpreter and the lookups hand out pointers into it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LunoTable {
    /// The two words at `+0` (no retail access besides the replay stream).
    pub base: [u32; 2],
    /// The number of references (a table is freed when it reaches 0).
    pub refcount: u32,
    /// The bucket count minus one.
    pub modulus: u32,
    /// The node array (guest pointer: a count word 0x10 bytes before it, 0x20-byte nodes).
    pub nodes: u32,
}

impl GuestObject for LunoTable {
    fn load(bus: &mut Bus, addr: u32) -> Self {
        let w = |bus: &mut Bus, o: u32| bus.read32(addr.wrapping_add(o));
        LunoTable {
            base: [w(bus, 0), w(bus, 4)],
            refcount: w(bus, TB_REFCOUNT),
            modulus: w(bus, TB_MODULUS),
            nodes: w(bus, TB_NODES),
        }
    }

    fn store(&self, bus: &mut Bus, addr: u32) {
        for (o, v) in [
            (0, self.base[0]),
            (4, self.base[1]),
            (TB_REFCOUNT, self.refcount),
            (TB_MODULUS, self.modulus),
            (TB_NODES, self.nodes),
        ] {
            bus.write32(addr.wrapping_add(o), v);
        }
    }
}

impl LunoTable {
    /// The first node of the bucket of the key word `word` (`nodes[word % modulus]`; the
    /// hardware's answer for a zero modulus).
    pub fn bucket_node(&self, word: u32) -> u32 {
        self.nodes.wrapping_add(divu_rem(word, self.modulus) << 5)
    }

    /// One reference less; whether none are left.
    pub fn release_ref(&mut self) -> bool {
        self.refcount = self.refcount.wrapping_sub(1);
        self.refcount == 0
    }

    /// One reference more.
    pub fn add_ref(&mut self) {
        self.refcount = self.refcount.wrapping_add(1);
    }
}

/// The table at `addr`, to change (loaded from its block the first time).
fn table_mut(c: &mut Cpu, addr: u32) -> &mut LunoTable {
    c.object::<LunoTable>(addr)
}

/// The table at `addr`, read (a block no typed code has written is read as it is).
fn table_at(c: &mut Cpu, addr: u32) -> LunoTable {
    c.read_object::<LunoTable, _>(addr, |t| *t)
}

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// An unaligned-safe 8-byte copy (`ldl/ldr` + `sdl/sdr`): the first two words of a value.
fn copy8(c: &mut Cpu, d: u32, s: u32) {
    let lo = rd32(c, s);
    let hi = rd32(c, s.wrapping_add(4));
    wr32(c, d, lo);
    wr32(c, d.wrapping_add(4), hi);
}

/// `div` on 32-bit values as the hardware answers: `(quotient, remainder)` (a zero divisor gives
/// `n < 0 ? 1 : -1` and `n`).
fn div_rem(n: i32, d: i32) -> (i32, i32) {
    if d == 0 {
        (if n < 0 { 1 } else { -1 }, n)
    } else if n == i32::MIN && d == -1 {
        (i32::MIN, 0)
    } else {
        (n / d, n % d)
    }
}

/// `n % d` unsigned as `divu` answers (a zero divisor leaves `n`).
fn divu_rem(n: u32, d: u32) -> u32 {
    if d == 0 { n } else { n % d }
}

/// The address of the value `i` of the register file `*vm` (12 bytes each).
fn reg(c: &mut Cpu, vm: u32, i: u32) -> u32 {
    rd32(c, vm).wrapping_add(i.wrapping_mul(V_SIZE))
}

/// A counted table reference in `d` is released (`cLunoTable_dtor(d, 2)`).
fn release(c: &mut Cpu, d: u32) -> R<()> {
    if rd32(c, d.wrapping_add(V_TYPE)) == T_TABLE {
        call_table_dtor(c, d, 2)?;
    }
    Ok(())
}

/// `*d = *s` (`cLunoVar::operator=`): release the old table reference, clear, then copy a table
/// reference (counted), a function pair (8 bytes) or the plain word, and the type (read again
/// after the copy).
fn assign_value(c: &mut Cpu, d: u32, s: u32) -> R<()> {
    release(c, d)?;
    wr32(c, d.wrapping_add(V_TYPE), 0);
    wr32(c, d, 0);
    match rd32(c, s.wrapping_add(V_TYPE)) {
        T_TABLE => {
            call_table_assign(c, d, s)?;
        }
        T_FUNC => copy8(c, d, s),
        _ => {
            let w = rd32(c, s);
            wr32(c, d, w);
        }
    }
    let t = rd32(c, s.wrapping_add(V_TYPE));
    wr32(c, d.wrapping_add(V_TYPE), t);
    Ok(())
}

/// `*d = {word, ty}` for a plain word (the old table reference released first).
fn store_scalar(c: &mut Cpu, d: u32, ty: u32, word: u32) -> R<()> {
    release(c, d)?;
    wr32(c, d.wrapping_add(V_TYPE), 0);
    wr32(c, d, 0);
    wr32(c, d, word);
    wr32(c, d.wrapping_add(V_TYPE), ty);
    Ok(())
}

/// The key comparison of the table lookups (`a` the stored key, `b` the one looked up): the same
/// type compares the words, a float key against an int one as floats, an int against a float one
/// after truncation, an id against an int by word.
fn key_equals(c: &mut Cpu, a: u32, b: u32) -> bool {
    let at = rd32(c, a.wrapping_add(V_TYPE));
    let bt = rd32(c, b.wrapping_add(V_TYPE));
    let aw = rd32(c, a);
    let bw = rd32(c, b);
    if bt == at {
        aw == bw
    } else if at == T_FLOAT && bt == T_INT {
        FpuF32(aw).eq_s(FpuF32::from_i32(bw as i32))
    } else if at == T_INT && bt == T_FLOAT {
        aw as i32 == FpuF32(bw).to_i32()
    } else if at == T_ID && bt == T_INT {
        aw == bw
    } else {
        false
    }
}

// --- The small value functions. ----------------------------------------------------------------

/// `void* LunoVM_PassThrough(void* value)` (0x2224a8), also the integer and float views of a
/// value (`LunoVMRegister_AsInt` 0x226610, `LunoVMRegister_AsFloat` 0x226618): the same word.
pub fn pass_through(v: u32) -> u32 {
    v
}

/// `void* LunoVMRegister_SetRaw(Register* r, void* value, void* tag)` (0x226600): store the
/// value and its tag in the register object.
pub fn register_set_raw(c: &mut Cpu, r: u32, value: u32, tag: u32) {
    wr32(c, r.wrapping_add(4), tag);
    wr32(c, r, value);
}

/// `void LunoVMRegister_dtor(cLunoValue* self, int flags)` (0x225b90): release a table
/// reference when the value's type is 4, clear the type, and free the value when `flags & 1`.
pub fn register_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    release(c, this)?;
    wr32(c, this.wrapping_add(V_TYPE), 0);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `cLunoTable_ctor(mem, n)` (0x224da0): clear the table pointer, build the table, return the
/// object.
pub fn table_ctor(c: &mut Cpu, this: u32, n: u32) -> R<u32> {
    wr32(c, this, 0);
    call_table_alloc(c, this, n)?;
    Ok(this)
}

/// `void cLunoTable_FreeData(cLunoTableRef* ref)` (0x224f30): destroy and clear the table the
/// reference holds.
pub fn table_free_data(c: &mut Cpu, this: u32) -> R<()> {
    let table = rd32(c, this);
    if table != 0 {
        call_luno_table_dtor(c, table, 3)?;
    }
    wr32(c, this, 0);
    Ok(())
}

/// `void cLunoTableEntry_dtor(cLunoTableEntry* self, int flags)` (0x226768): restore the vtable
/// word, destroy the owned child through its vtable (slot 1, flags 3), destroy the two embedded
/// values and free the entry when `flags & 1`.
pub fn table_entry_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this.wrapping_add(ND_VTABLE), NODE_VTABLE);
    let child = rd32(c, this.wrapping_add(ND_NEXT));
    if child != 0 {
        gvcall(c, child, ND_VTABLE, SLOT_DTOR, &[3])?;
    }
    call_register_dtor(c, this.wrapping_add(ND_VALUE), 2)?;
    call_register_dtor(c, this, 2)?;
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void LunoTable_dtor(LunoTable* self, int flags)` (0x224d00): destroy every node of the block
/// at `+0x10` (0x20 bytes each, the count at block-0x10) through its vtable, last to first, free
/// the block, and delete the table when `flags & 1`.
pub fn luno_table_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    let nodes = table_at(c, this).nodes;
    if nodes != 0 {
        let count = rd32(c, nodes.wrapping_sub(0x10));
        let end = nodes.wrapping_add(count << 5);
        if nodes != end {
            let mut e = end.wrapping_sub(ND_SIZE);
            loop {
                gvcall(c, e, ND_VTABLE, SLOT_DTOR, &[0])?;
                let more = table_at(c, this).nodes != e;
                e = e.wrapping_sub(ND_SIZE);
                if !more {
                    break;
                }
            }
        }
        let block = table_at(c, this).nodes.wrapping_sub(0x10);
        ssx3_game_mem::delete::call_ea_mem_free_a(c, block)?;
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `cLunoTableRef::~cLunoTableRef(int flags)` (0x224df0): drop one reference to the shared table
/// (`refcount`, +0x8); the last reference frees the table's data (`cLunoTable_FreeData(self)`).
/// `flags & 1` also deletes the reference itself.
pub fn table_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    let table = rd32(c, this);
    if table_mut(c, table).release_ref() {
        call_table_free_data(c, this)?;
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `cLunoTableRef* cLunoTable_Assign(cLunoTableRef* self, cLunoTableRef* other)` (0x225068):
/// reference assignment. When the tables differ, drops the old reference (freeing the table at
/// refcount 0), takes `other`'s table and increments its refcount; returns `self`.
pub fn table_assign(c: &mut Cpu, this: u32, other: u32) -> R<u32> {
    let old = rd32(c, this);
    let new = rd32(c, other);
    if old != new {
        if old != 0 && table_mut(c, old).release_ref() {
            call_table_free_data(c, this)?;
        }
        let new = rd32(c, other);
        wr32(c, this, new);
        table_mut(c, new).add_ref();
    }
    Ok(this)
}

/// `void cLunoTable_Alloc(cLunoTableRef* ref, int n)` (0x224e50): allocate a table object (0x14
/// bytes: nodes, refcount, modulus) into `ref->table`, then an `n`-node array (0x20 bytes each,
/// behind a count word) whose nodes are cleared and given their vtable word; `modulus = n - 1`
/// and `refcount = 1`.
pub fn table_alloc(c: &mut Cpu, this: u32, n: u32) -> R<u32> {
    let table =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x14, NAME_TABLE, FLAGS_A, 0)?;
    wr32(c, this, table);
    {
        let t = table_mut(c, table);
        t.nodes = 0;
        t.refcount = 0;
        t.modulus = 0;
    }
    let size = (n << 5) | 0x10;
    let block =
        ssx3_game_mem::allocate::call_operator_new_named_a(c, size, NAME_NODES, FLAGS_A, 0)?;
    wr32(c, block, n);
    let nodes = block.wrapping_add(0x10);
    let mut node = nodes;
    for _ in 0..n {
        wr32(c, node.wrapping_add(ND_VTABLE), NODE_VTABLE);
        wr32(c, node.wrapping_add(8), 0);
        wr32(c, node, 0);
        wr32(c, node.wrapping_add(ND_VALUE_TYPE), 0);
        wr32(c, node.wrapping_add(ND_VALUE), 0);
        wr32(c, node.wrapping_add(ND_NEXT), 0);
        node = node.wrapping_add(ND_SIZE);
    }
    let t = rd32(c, this);
    table_mut(c, table).nodes = nodes;
    table_mut(c, t).modulus = n.wrapping_sub(1);
    let t = rd32(c, this);
    table_mut(c, t).refcount = 1;
    Ok(table)
}

/// `void cLunoTable::set(cLunoTable* self, const cLunoValue* key, const cLunoValue* val)`
/// (0x225338): the hash table's insert/update of `key -> val` (keys of type 0 are ignored): the
/// bucket is `key.word0 % modulus`; an empty bucket takes key and value in place, a matching key
/// is overwritten (a value that becomes nil unlinks and deletes its chained node), otherwise a
/// new 0x20-byte node is allocated and linked after the chain's last node (only for a non-nil
/// value).
pub fn table_set(c: &mut Cpu, this: u32, key: u32, val: u32) -> R<()> {
    if rd32(c, key.wrapping_add(V_TYPE)) == T_NIL {
        return Ok(());
    }
    let table = rd32(c, this);
    let kw = rd32(c, key);
    let n = table_at(c, table).bucket_node(kw);
    if rd32(c, n.wrapping_add(ND_VALUE_TYPE)) == 0 {
        assign_value(c, n, key)?;
        assign_value(c, n.wrapping_add(ND_VALUE), val)?;
        return Ok(());
    }
    if key_equals(c, n, key) {
        assign_value(c, n.wrapping_add(ND_VALUE), val)?;
        return Ok(());
    }
    let mut prev = n;
    let mut cur = rd32(c, n.wrapping_add(ND_NEXT));
    while cur != 0 {
        if key_equals(c, cur, key) {
            assign_value(c, cur.wrapping_add(ND_VALUE), val)?;
            if rd32(c, cur.wrapping_add(ND_VALUE_TYPE)) == 0 {
                let next = rd32(c, cur.wrapping_add(ND_NEXT));
                wr32(c, prev.wrapping_add(ND_NEXT), next);
                gvcall(c, cur, ND_VTABLE, SLOT_DTOR, &[3])?;
            }
            return Ok(());
        }
        prev = cur;
        cur = rd32(c, cur.wrapping_add(ND_NEXT));
    }
    if rd32(c, val.wrapping_add(V_TYPE)) != T_NIL {
        let node =
            ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x20, NAME_NODE, FLAGS_2, 0)?;
        wr32(c, node.wrapping_add(ND_VALUE_TYPE), 0);
        wr32(c, node.wrapping_add(ND_VALUE), 0);
        wr32(c, node.wrapping_add(ND_VTABLE), NODE_VTABLE);
        wr32(c, node.wrapping_add(V_TYPE), 0);
        wr32(c, node, 0);
        assign_value(c, node, key)?;
        assign_value(c, node.wrapping_add(ND_VALUE), val)?;
        wr32(c, node.wrapping_add(ND_NEXT), 0);
        wr32(c, prev.wrapping_add(ND_NEXT), node);
    }
    Ok(())
}

// --- Streams. ----------------------------------------------------------------------------------

/// `void LunoVMRegister_WritePtr(LunoVMRegister* self, Stream* out, int base)` (0x224c00): write
/// a pointer register as two words through the stream's write slot: the pointer relative to
/// `base`, then the register's second word.
pub fn register_write_ptr(c: &mut Cpu, this: u32, out: u32, base: u32) -> R<()> {
    lend(c, 0x10, |c, buf| {
        let off = rd32(c, this).wrapping_sub(base);
        wr32(c, buf, off);
        gvcall(c, out, 0, SLOT_WRITE, &[buf, 4])?;
        let w = rd32(c, this.wrapping_add(4));
        wr32(c, buf.wrapping_add(4), w);
        gvcall(c, out, 0, SLOT_WRITE, &[buf.wrapping_add(4), 4])?;
        Ok(())
    })
}

/// `void LunoVMRegister_ReadPtr(LunoVMRegister* self, Stream* stream, int base)` (0x224c78): read
/// a 32-bit offset and a 32-bit second word from the stream (read slot) and publish
/// `base + offset` at `self[0]` and the second word at `self[1]`.
pub fn register_read_ptr(c: &mut Cpu, this: u32, stream: u32, base: u32) -> R<()> {
    lend(c, 0x10, |c, buf| {
        gvcall(c, stream, 0, SLOT_READ, &[buf, 4])?;
        let v = rd32(c, buf);
        wr32(c, this, base.wrapping_add(v));
        gvcall(c, stream, 0, SLOT_READ, &[buf.wrapping_add(4), 4])?;
        let w = rd32(c, buf.wrapping_add(4));
        wr32(c, this.wrapping_add(4), w);
        Ok(())
    })
}

/// `void LunoVMRegister_Read(cLunoValue* self, Stream** stream, int base)` (0x225ca0): read one
/// value from `stream` into `self`. A type of 5 reads a pointer pair, 4 a table (a fresh table
/// reference filled by `cLunoTable_Read`, then assigned); anything else is stored as the type
/// and the stream's next word. A table value at `self` is released first.
pub fn register_read(c: &mut Cpu, this: u32, stream: u32, base: u32) -> R<()> {
    let ty = lend(c, 0x10, |c, int| -> R<u32> {
        gvcall(c, stream, 0, SLOT_READ, &[int, 4])?;
        Ok(rd32(c, int))
    })?;
    if ty == T_FUNC {
        lend(c, 0x10, |c, tmp| {
            wr32(c, tmp, 0);
            wr32(c, tmp.wrapping_add(4), 0);
            call_register_read_ptr(c, tmp, stream, base)?;
            release(c, this)?;
            wr32(c, this.wrapping_add(V_TYPE), 0);
            wr32(c, this, 0);
            copy8(c, this, tmp);
            wr32(c, this.wrapping_add(V_TYPE), ty);
            Ok(())
        })
    } else if ty == T_TABLE {
        lend(c, 0x10, |c, tmp| {
            call_table_ctor(c, tmp, 0x20)?;
            call_table_read(c, tmp, stream, base)?;
            release(c, this)?;
            wr32(c, this.wrapping_add(V_TYPE), 0);
            wr32(c, this, 0);
            call_table_assign(c, this, tmp)?;
            wr32(c, this.wrapping_add(V_TYPE), ty);
            call_table_dtor(c, tmp, 2)?;
            Ok(())
        })
    } else {
        wr32(c, this.wrapping_add(V_TYPE), ty);
        gvcall(c, stream, 0, SLOT_READ, &[this, 4])?;
        Ok(())
    }
}

/// `void LunoVMRegister_Write(cLunoValue* self, Stream* stream, int base)` (0x225be8): save a
/// value: its type tag (4 bytes), then a pointer relative to `base` (`WritePtr`) for a function
/// pair, a table (`cLunoTable_Write`), or the 4-byte payload.
pub fn register_write(c: &mut Cpu, this: u32, stream: u32, base: u32) -> R<()> {
    gvcall(c, stream, 0, SLOT_WRITE, &[this.wrapping_add(V_TYPE), 4])?;
    match rd32(c, this.wrapping_add(V_TYPE)) {
        T_FUNC => {
            call_register_write_ptr(c, this, stream, base)?;
        }
        T_TABLE => {
            call_table_write(c, this, stream, base)?;
        }
        _ => {
            gvcall(c, stream, 0, SLOT_WRITE, &[this, 4])?;
        }
    }
    Ok(())
}

/// One live entry of [`table_write`]: the key and the value through `LunoVMRegister_Write` (the
/// old body also counted the entries down in a stack word nothing read).
fn write_entry(c: &mut Cpu, key: u32, value: u32, stream: u32, base: u32) -> R<()> {
    call_register_write(c, key, stream, base)?;
    call_register_write(c, value, stream, base)?;
    Ok(())
}

/// `void cLunoTable_Write(cLunoTableRef* self, Stream* stream, int base)` (0x2257e0): save a
/// table: the table pointer (8 bytes), the number of live entries (non-nil values over every
/// bucket and its chain), then each live entry's key and value (`LunoVMRegister_Write`).
pub fn table_write(c: &mut Cpu, this: u32, stream: u32, base: u32) -> R<()> {
    let table = rd32(c, this);
    // The stream copies the table's first 8 bytes from guest memory.
    c.release_object(table);
    gvcall(c, stream, 0, SLOT_WRITE, &[table, 8])?;
    // Count the live entries.
    let mut live = 0u32;
    let tp = rd32(c, this);
    let t = table_at(c, tp);
    let modulus = t.modulus as i32;
    let mut node = t.nodes;
    if modulus >= 0 {
        let mut count = 0u32;
        let mut i = 0i32;
        loop {
            if rd32(c, node.wrapping_add(ND_VALUE_TYPE)) != 0 {
                count = count.wrapping_add(1);
            }
            let mut link = rd32(c, node.wrapping_add(ND_NEXT));
            i = i.wrapping_add(1);
            let next = node.wrapping_add(ND_SIZE);
            while link != 0 {
                if rd32(c, link.wrapping_add(ND_VALUE_TYPE)) != 0 {
                    count = count.wrapping_add(1);
                }
                link = rd32(c, link.wrapping_add(ND_NEXT));
            }
            node = next;
            if modulus < i {
                break;
            }
        }
        live = count;
    }
    // The count goes through a word lent to the stream; it is read back after the write.
    let live = lend(c, 0x10, |c, buf| -> R<u32> {
        wr32(c, buf, live);
        gvcall(c, stream, 0, SLOT_WRITE, &[buf, 4])?;
        Ok(rd32(c, buf))
    })?;
    // Write them.
    if (live as i32) > 0 {
        let tp = rd32(c, this);
        let t = table_at(c, tp);
        let modulus = t.modulus as i32;
        let mut node = t.nodes;
        if modulus >= 0 {
            let mut i = 0i32;
            loop {
                if rd32(c, node.wrapping_add(ND_VALUE_TYPE)) != 0 {
                    write_entry(c, node, node.wrapping_add(ND_VALUE), stream, base)?;
                }
                let mut link = rd32(c, node.wrapping_add(ND_NEXT));
                i = i.wrapping_add(1);
                let next = node.wrapping_add(ND_SIZE);
                while link != 0 {
                    if rd32(c, link.wrapping_add(ND_VALUE_TYPE)) != 0 {
                        write_entry(c, link, link.wrapping_add(ND_VALUE), stream, base)?;
                    }
                    link = rd32(c, link.wrapping_add(ND_NEXT));
                }
                let tp = rd32(c, this);
                let m = table_at(c, tp).modulus as i32;
                node = next;
                if m < i {
                    break;
                }
            }
        }
    }
    Ok(())
}

// --- The VM. -----------------------------------------------------------------------------------

/// `void LunoVM_Call(cLunoValue** out, LunoState* state, cLunoValue* table, void* ctx)`
/// (0x2224b8): run a Luno script function. Allocates the register file (`n` values, `n` read
/// from the function record at `*state + *(*state + 4) + 8`, a 16-byte count header in front,
/// every value's word0 and type cleared), stores it in `*out`, sets register 0 to a reference to
/// `table` and register 1 to a copy of the VM default value (`gLunoNil`: a table reference is
/// counted, a pair copied as 8 bytes, anything else as one word), each first releasing an old
/// table reference, then runs `LunoVM_Execute(out, state, ctx)`.
pub fn vm_call(c: &mut Cpu, out: u32, state: u32, table: u32, ctx: u32) -> R<()> {
    let script = rd32(c, state);
    let code_off = rd32(c, script.wrapping_add(4));
    let record = script.wrapping_add(code_off);
    let n = rd32(c, record.wrapping_add(8));
    let size = n.wrapping_mul(V_SIZE).wrapping_add(0x10);
    let block = ssx3_game_mem::allocate::call_operator_new_named_a(c, size, NAME_CALL, FLAGS_2, 0)?;
    let regs = block.wrapping_add(0x10);
    wr32(c, block, n);
    let mut v = regs;
    for _ in 0..n {
        wr32(c, v.wrapping_add(V_TYPE), 0);
        wr32(c, v, 0);
        v = v.wrapping_add(V_SIZE);
    }
    // Register 0: release an old table reference, then reference `table`.
    let t0 = rd32(c, regs.wrapping_add(V_TYPE));
    wr32(c, out, regs);
    if t0 == T_TABLE {
        call_table_dtor(c, regs, 2)?;
    }
    wr32(c, regs.wrapping_add(V_TYPE), 0);
    wr32(c, regs, 0);
    call_table_assign(c, regs, table)?;
    let file = rd32(c, out);
    wr32(c, regs.wrapping_add(V_TYPE), T_TABLE);
    // Register 1: release an old table reference, then a copy of the default value.
    let reg1 = file.wrapping_add(V_SIZE);
    if rd32(c, reg1.wrapping_add(V_TYPE)) == T_TABLE {
        call_table_dtor(c, reg1, 2)?;
    }
    wr32(c, reg1.wrapping_add(V_TYPE), 0);
    wr32(c, reg1, 0);
    match rd32(c, NIL + V_TYPE) {
        T_TABLE => {
            call_table_assign(c, reg1, NIL)?;
        }
        T_FUNC => copy8(c, reg1, NIL),
        _ => {
            let w = rd32(c, NIL);
            wr32(c, reg1, w);
        }
    }
    let t = rd32(c, NIL + V_TYPE);
    wr32(c, reg1.wrapping_add(V_TYPE), t);
    call_vm_execute(c, out, state, ctx)?;
    Ok(())
}

// --- The interpreter. --------------------------------------------------------------------------
//
// An instruction word is `op | A << 8 | B << 16 | C << 24`; jumps keep their target in the top
// 16 bits, the ops that take a constant (20..23, 29, 36..39) read it from the next word. The
// register file is `*vm` (12-byte values); the argument array (`cLunoArg`, 16 bytes
// `{index, value}`) is allocated for the function's `NumArgs`.

const NO_ARGS: [u32; 0] = [];

/// The time one backward jump of a script lets pass, and how much a loop may use up (two seconds
/// of the machine) before it halts.
const LOOP_STEP: Time = Time::from_cycles(64);
const LOOP_LIMIT: Time = Time::from_secs(2);

/// What the interpreter's ops share: the VM (`*vm` = the register file), the code, the result
/// value, the argument array and the guest memory lent to the ops' callees (the result temporary
/// at `+0`, the `cLunoVM` object of op 27 at `+0x10`, the for-loop sum at `+0x20`).
struct Exec {
    vm: u32,
    code: u32,
    ops: u32,
    num_ops: i32,
    result: u32,
    args: u32,
    buf: u32,
}

/// The constant word after the current instruction.
fn imm(c: &mut Cpu, st: &Exec, pc: &mut i32) -> u32 {
    let k = rd32(c, st.ops.wrapping_add((*pc as u32) << 2));
    *pc = pc.wrapping_add(1);
    k
}

/// A nil temporary at `tmp` (a copy of `gLunoNil`).
fn temp_nil(c: &mut Cpu, tmp: u32) {
    copy8(c, tmp, NIL);
    let t = rd32(c, NIL + V_TYPE);
    wr32(c, tmp.wrapping_add(V_TYPE), t);
}

#[derive(Clone, Copy, PartialEq)]
enum Cmp {
    Eq,
    Ne,
    Ge,
    Gt,
    Le,
    Lt,
}

fn pick<T: PartialOrd>(cmp: Cmp, x: T, y: T) -> bool {
    match cmp {
        Cmp::Eq => x == y,
        Cmp::Ne => x != y,
        Cmp::Ge => x >= y,
        Cmp::Gt => x > y,
        Cmp::Le => x <= y,
        Cmp::Lt => x < y,
    }
}

/// The comparison ops (`m_Regs[B] <cmp> m_Regs[C]`, `bp`/`cp` the values): equal types compare
/// the raw words (ordered ones as signed ints), a float against an int as floats, an int
/// against a float after truncation, an id against an int (ordered ones as unsigned words);
/// anything else is false.
fn compare(c: &mut Cpu, bp: u32, cp: u32, cmp: Cmp) -> bool {
    let bt = rd32(c, bp.wrapping_add(V_TYPE));
    let ct = rd32(c, cp.wrapping_add(V_TYPE));
    let bw = rd32(c, bp);
    let cw = rd32(c, cp);
    if bt == ct {
        if matches!(cmp, Cmp::Eq | Cmp::Ne) {
            pick(cmp, bw, cw)
        } else {
            pick(cmp, bw as i32, cw as i32)
        }
    } else if bt == T_FLOAT && ct == T_INT {
        let x = FpuF32(bw);
        let y = FpuF32::from_i32(cw as i32);
        match cmp {
            Cmp::Eq => x.eq_s(y),
            Cmp::Ne => !x.eq_s(y),
            Cmp::Ge => y.le(x),
            Cmp::Gt => y.lt(x),
            Cmp::Le => x.le(y),
            Cmp::Lt => x.lt(y),
        }
    } else if bt == T_INT && ct == T_FLOAT {
        pick(cmp, bw as i32, FpuF32(cw).to_i32())
    } else if bt == T_ID && ct == T_INT {
        pick(cmp, bw, cw)
    } else {
        false
    }
}

/// Whether the loop of op 36 continues: `A <= B` (counting up) or `A >= B` (down), by the types
/// as in [`compare`].
fn for_continues(c: &mut Cpu, ap: u32, bp: u32, up: bool) -> bool {
    let at = rd32(c, ap.wrapping_add(V_TYPE));
    let bt = rd32(c, bp.wrapping_add(V_TYPE));
    let aw = rd32(c, ap);
    let bw = rd32(c, bp);
    let cmp = if up { Cmp::Le } else { Cmp::Ge };
    if at == bt {
        pick(cmp, aw as i32, bw as i32)
    } else if at == T_FLOAT && bt == T_INT {
        let x = FpuF32(aw);
        let y = FpuF32::from_i32(bw as i32);
        if up { x.le(y) } else { y.le(x) }
    } else if at == T_INT && bt == T_FLOAT {
        pick(cmp, aw as i32, FpuF32(bw).to_i32())
    } else if at == T_ID && bt == T_INT {
        pick(cmp, aw, bw)
    } else {
        false
    }
}

/// `isTrue` of the value at `p`: nil is false, ints and ids by their word, floats `!= 0.0`,
/// anything else true.
fn truth(c: &mut Cpu, p: u32) -> bool {
    let w = rd32(c, p);
    match rd32(c, p.wrapping_add(V_TYPE)) {
        T_NIL => false,
        T_INT | T_ID => w != 0,
        T_FLOAT => !FpuF32(w).eq_s(FpuF32::ZERO),
        _ => true,
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Arith {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
}

/// What an arithmetic op put in the result temporary.
enum Out {
    Float(u32),
    Int(u32),
    Id(u32),
    Nil,
}

/// Ops 12..17: `m_Regs[A] = m_Regs[B] <op> m_Regs[C]`: equal types (floats, ints; ids for add;
/// ints only for mod), float and int (the int converted), int and float (the float truncated);
/// anything else nil. The result is built in the temporary, assigned and released.
fn arith(c: &mut Cpu, st: &Exec, k: Arith, a: u32, b: u32, cc: u32) -> R<()> {
    let bp = reg(c, st.vm, b);
    let cp = reg(c, st.vm, cc);
    let bt = rd32(c, bp.wrapping_add(V_TYPE));
    let ct = rd32(c, cp.wrapping_add(V_TYPE));
    let bw = rd32(c, bp);
    let cw = rd32(c, cp);
    let fop = |x: FpuF32, y: FpuF32| -> u32 {
        match k {
            Arith::Add => (x + y).0,
            Arith::Sub => (x - y).0,
            Arith::Mul => (x * y).0,
            _ => x.div(y).0,
        }
    };
    let iop = |x: u32, y: u32| -> u32 {
        match k {
            Arith::Add => x.wrapping_add(y),
            Arith::Sub => x.wrapping_sub(y),
            Arith::Mul => x.wrapping_mul(y),
            Arith::Div => div_rem(x as i32, y as i32).0 as u32,
            Arith::Mod => div_rem(x as i32, y as i32).1 as u32,
        }
    };
    let out = if k == Arith::Mod {
        if bt == T_INT && ct == T_INT {
            Out::Int(iop(bw, cw))
        } else {
            Out::Nil
        }
    } else if bt == ct {
        match bt {
            T_FLOAT => Out::Float(fop(FpuF32(bw), FpuF32(cw))),
            T_INT => Out::Int(iop(bw, cw)),
            T_ID if k == Arith::Add => Out::Id(bw.wrapping_add(cw)),
            _ => Out::Nil,
        }
    } else if bt == T_FLOAT && ct == T_INT {
        Out::Float(fop(FpuF32(bw), FpuF32::from_i32(cw as i32)))
    } else if bt == T_INT && ct == T_FLOAT {
        Out::Int(iop(bw, FpuF32(cw).to_i32() as u32))
    } else {
        Out::Nil
    };
    let tmp = st.buf;
    match out {
        Out::Float(w) => {
            wr32(c, tmp.wrapping_add(V_TYPE), T_FLOAT);
            let p = call_pass_through_226618(c, tmp)?;
            wr32(c, p, w);
        }
        Out::Int(w) => {
            wr32(c, tmp.wrapping_add(V_TYPE), T_INT);
            let p = call_pass_through_226610(c, tmp)?;
            wr32(c, p, w);
        }
        Out::Id(w) => {
            wr32(c, tmp.wrapping_add(V_TYPE), T_ID);
            let p = call_pass_through_226620(c, tmp)?;
            wr32(c, p, w);
        }
        Out::Nil => temp_nil(c, tmp),
    }
    let d = reg(c, st.vm, a);
    assign_value(c, d, tmp)?;
    call_register_dtor(c, tmp, 2)?;
    Ok(())
}

/// One instruction (`word`, already fetched; `pc` the next one).
fn exec_op(c: &mut Cpu, st: &Exec, depth: &mut u32, pc: &mut i32, word: u32) -> R<()> {
    let op = word & 0xff;
    let a = (word >> 8) & 0xff;
    let b = (word >> 16) & 0xff;
    let cc = word >> 24;
    let tmp = st.buf;
    match op {
        0 => *pc = (word >> 16) as i32,
        1 | 2 => {
            let p = reg(c, st.vm, a);
            if truth(c, p) == (op == 1) {
                *pc = (word >> 16) as i32;
            }
        }
        3..=8 => {
            let cmp = [Cmp::Eq, Cmp::Ne, Cmp::Ge, Cmp::Gt, Cmp::Le, Cmp::Lt][(op - 3) as usize];
            let bp = reg(c, st.vm, b);
            let cp = reg(c, st.vm, cc);
            let r = compare(c, bp, cp, cmp);
            let d = reg(c, st.vm, a);
            store_scalar(c, d, T_INT, r as u32)?;
        }
        9 | 10 => {
            let bp = reg(c, st.vm, b);
            let cp = reg(c, st.vm, cc);
            let bt = rd32(c, bp.wrapping_add(V_TYPE));
            let ct = rd32(c, cp.wrapping_add(V_TYPE));
            let bw = rd32(c, bp);
            let cw = rd32(c, cp);
            let r = if op == 9 {
                if ct == T_NIL {
                    bt != T_NIL && bw != 0
                } else {
                    bt != T_NIL && (bw != 0 || cw != 0)
                }
            } else {
                ct != T_NIL && bt != T_NIL && bw != 0 && cw != 0
            };
            let d = reg(c, st.vm, a);
            store_scalar(c, d, T_INT, r as u32)?;
        }
        11 | 19 => {
            let d = reg(c, st.vm, a);
            let s = reg(c, st.vm, b);
            assign_value(c, d, s)?;
        }
        12 => arith(c, st, Arith::Add, a, b, cc)?,
        13 => arith(c, st, Arith::Sub, a, b, cc)?,
        14 => arith(c, st, Arith::Mul, a, b, cc)?,
        15 => arith(c, st, Arith::Div, a, b, cc)?,
        16 => {
            // Power is not implemented for any operand types: nil.
            temp_nil(c, tmp);
            let d = reg(c, st.vm, a);
            assign_value(c, d, tmp)?;
            call_register_dtor(c, tmp, 2)?;
        }
        17 => arith(c, st, Arith::Mod, a, b, cc)?,
        18 => {
            let (t, k, v) = (reg(c, st.vm, a), reg(c, st.vm, b), reg(c, st.vm, cc));
            call_table_set(c, t, k, v)?;
        }
        20..=23 => {
            let k = imm(c, st, pc);
            let ty = match op {
                20 => T_ID,
                23 => T_FLOAT,
                _ => T_INT,
            };
            let d = reg(c, st.vm, a);
            store_scalar(c, d, ty, k)?;
        }
        24 => {
            let (t, k) = (reg(c, st.vm, b), reg(c, st.vm, cc));
            let found = call_table_find(c, t, k)?;
            let d = reg(c, st.vm, a);
            assign_value(c, d, found)?;
        }
        25 => {
            let p = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
                c,
                4,
                NAME_NEW_TABLE,
                FLAGS_2,
                0,
            )?;
            let t = call_table_ctor(c, p, 0x20)?;
            let d = reg(c, st.vm, a);
            release(c, d)?;
            wr32(c, d.wrapping_add(V_TYPE), 0);
            wr32(c, d, 0);
            call_table_assign(c, d, t)?;
            wr32(c, d.wrapping_add(V_TYPE), T_TABLE);
        }
        27 => {
            let bp = reg(c, st.vm, b);
            if rd32(c, bp.wrapping_add(V_TYPE)) == T_NIL {
                gcall(c, RETURN_ZERO, NO_ARGS)?;
            } else {
                let vmobj = tmp.wrapping_add(0x10);
                call_pass_through_2224a8(c, vmobj)?;
                let regs = rd32(c, st.vm);
                let bp = reg(c, st.vm, b);
                let cp = reg(c, st.vm, cc);
                let ap = reg(c, st.vm, a);
                c.g[T0][0] = sx(ap);
                gcall(c, CALL_WITH_ARG, [vmobj, bp, regs, cp])?;
            }
        }
        28 => {
            let (t, k, v) = (reg(c, st.vm, a), reg(c, st.vm, b), reg(c, st.vm, cc));
            call_table_set(c, t, k, v)?;
            let kp = reg(c, st.vm, b);
            let w = rd32(c, kp).wrapping_add(1);
            wr32(c, kp, w);
        }
        29 => {
            let k = imm(c, st, pc);
            call_register_set_raw(c, tmp, st.code, k)?;
            let d = reg(c, st.vm, a);
            release(c, d)?;
            wr32(c, d.wrapping_add(V_TYPE), 0);
            wr32(c, d, 0);
            copy8(c, d, tmp);
            wr32(c, d.wrapping_add(V_TYPE), T_FUNC);
        }
        30 => {
            let d = reg(c, st.vm, a);
            assign_value(c, d, NIL)?;
        }
        31 | 42 => {
            let s = if op == 31 { reg(c, st.vm, a) } else { NIL };
            assign_value(c, st.result, s)?;
            *pc = st.num_ops;
        }
        32 => {
            let slot = st.args.wrapping_add(*depth << 4);
            wr32(c, slot, a);
            let s = reg(c, st.vm, b);
            assign_value(c, slot.wrapping_add(4), s)?;
            *depth = depth.wrapping_add(1);
        }
        33 => {
            let f = rd32(c, C_FUNCTIONS.wrapping_add(b << 2));
            let first = st.args.wrapping_add(depth.wrapping_sub(cc) << 4);
            gcall(c, f, [tmp, cc, first])?;
            let d = reg(c, st.vm, a);
            assign_value(c, d, tmp)?;
            *depth = depth.wrapping_sub(cc);
            call_register_dtor(c, tmp, 2)?;
        }
        34 => {
            let bp = reg(c, st.vm, b);
            let w = rd32(c, bp);
            match rd32(c, bp.wrapping_add(V_TYPE)) {
                T_INT => {
                    wr32(c, tmp.wrapping_add(V_TYPE), T_INT);
                    let p = call_pass_through_226610(c, tmp)?;
                    wr32(c, p, (w == 0) as u32);
                }
                T_FLOAT => {
                    let zero = FpuF32(w).eq_s(FpuF32::ZERO);
                    wr32(c, tmp.wrapping_add(V_TYPE), T_INT);
                    let p = call_pass_through_226610(c, tmp)?;
                    wr32(c, p, zero as u32);
                }
                _ => temp_nil(c, tmp),
            }
            let d = reg(c, st.vm, a);
            assign_value(c, d, tmp)?;
            call_register_dtor(c, tmp, 2)?;
        }
        35 => {
            let bp = reg(c, st.vm, b);
            let w = rd32(c, bp);
            match rd32(c, bp.wrapping_add(V_TYPE)) {
                T_INT => {
                    wr32(c, tmp.wrapping_add(V_TYPE), T_INT);
                    let p = call_pass_through_226610(c, tmp)?;
                    wr32(c, p, w.wrapping_neg());
                }
                T_FLOAT => {
                    wr32(c, tmp.wrapping_add(V_TYPE), T_FLOAT);
                    let p = call_pass_through_226618(c, tmp)?;
                    wr32(c, p, (-FpuF32(w)).0);
                }
                _ => temp_nil(c, tmp),
            }
            let d = reg(c, st.vm, a);
            assign_value(c, d, tmp)?;
            call_register_dtor(c, tmp, 2)?;
        }
        36 => {
            let target = imm(c, st, pc) as i32;
            // The step is negative when `step < cLunoVar(0.0f)`: raw words, by the types.
            wr32(c, tmp.wrapping_add(V_TYPE), T_FLOAT);
            let p = call_pass_through_226618(c, tmp)?;
            wr32(c, p, 0);
            let sp_ = reg(c, st.vm, cc);
            let neg = match rd32(c, sp_.wrapping_add(V_TYPE)) {
                T_FLOAT => (rd32(c, sp_) as i32) < (rd32(c, tmp) as i32),
                T_INT => (rd32(c, sp_) as i32) < FpuF32(rd32(c, tmp)).to_i32(),
                _ => false,
            };
            call_register_dtor(c, tmp, 2)?;
            let ap = reg(c, st.vm, a);
            let bp = reg(c, st.vm, b);
            if for_continues(c, ap, bp, !neg) {
                let sum = tmp.wrapping_add(0x20);
                let step = reg(c, st.vm, cc);
                call_register_add(c, sum, ap, step)?;
                assign_value(c, ap, sum)?;
                call_register_dtor(c, sum, 2)?;
                *pc = target;
            }
        }
        37..=39 => {
            let k = imm(c, st, pc);
            let slot = st.args.wrapping_add(*depth << 4);
            wr32(c, slot, a);
            let ty = if op == 38 { T_FLOAT } else { T_INT };
            store_scalar(c, slot.wrapping_add(4), ty, k)?;
            *depth = depth.wrapping_add(1);
        }
        40 | 41 => {
            let slot = st.args.wrapping_add(*depth << 4);
            wr32(c, slot, a);
            let (ty, w) = if op == 40 {
                (T_INT, b)
            } else {
                (T_FLOAT, FpuF32::from_i32(b as i32).0)
            };
            store_scalar(c, slot.wrapping_add(4), ty, w)?;
            *depth = depth.wrapping_add(1);
        }
        // 26 and anything else: nothing.
        _ => {}
    }
    Ok(())
}

/// `void cLunoVM::execute(cLunoFunc func, cLunoVar& result)` (0x2227d0): `vm` = the VM (`*vm` =
/// the register file), `func` = the function (`{code, index}`), `result` = the result value.
/// Allocates the function's argument array (`NumArgs` of its record), runs its ops from `Start`
/// to the end of the code (or a return), then destroys the arguments and the register file.
pub fn vm_execute(c: &mut Cpu, vm: u32, func: u32, result: u32) -> R<()> {
    let code = rd32(c, func);
    let index = rd32(c, func.wrapping_add(4));
    let ops = code.wrapping_add(0x10);
    let ftab = rd32(c, code.wrapping_add(4));
    let num_ops = (ftab.wrapping_sub(0x10) >> 2) as i32;
    let entry = code.wrapping_add(ftab).wrapping_add(index << 4);
    let n_args = rd32(c, entry.wrapping_add(0xc)) as i32;
    let mut args = 0u32;
    if n_args > 0 {
        let n = n_args as u32;
        let size = (n << 4).wrapping_add(0x10);
        let block =
            ssx3_game_mem::allocate::call_operator_new_named_a(c, size, NAME_ARGS, FLAGS_A, 0)?;
        wr32(c, block, n);
        args = block.wrapping_add(0x10);
        let mut a = args;
        for _ in 0..n {
            wr32(c, a.wrapping_add(0xc), 0);
            wr32(c, a.wrapping_add(4), 0);
            a = a.wrapping_add(0x10);
        }
    }
    lend(c, 0x30, |c, buf| -> R<()> {
        let st = Exec {
            vm,
            code,
            ops,
            num_ops,
            result,
            args,
            buf,
        };
        let mut depth = 0u32;
        let mut pc = rd32(c, entry.wrapping_add(4)) as i32;
        let mut spent = Time::ZERO;
        while pc < num_ops {
            let at = pc;
            let word = rd32(c, ops.wrapping_add((pc as u32) << 2));
            pc = pc.wrapping_add(1);
            exec_op(c, &st, &mut depth, &mut pc, word)?;
            if pc <= at {
                // A backward jump: a script loop (often one that waits for something the
                // machine does over time) lets a little time pass and delivers what is due, as
                // the old body's per-instruction cycle charges and event checks did.
                pass(c, LOOP_STEP, At::Here);
                spent += LOOP_STEP;
                if spent > LOOP_LIMIT {
                    (c.hooks.fatal)(c, EXECUTE, "LunoVM_Execute: a script loop never ends");
                    return Ok(());
                }
            }
        }
        Ok(())
    })?;
    // delete[] args
    if args != 0 {
        let count = rd32(c, args.wrapping_sub(0x10));
        let end = args.wrapping_add(count << 4);
        if args != end {
            let mut e = end.wrapping_sub(0x10);
            loop {
                call_register_dtor(c, e.wrapping_add(4), 2)?;
                let more = args != e;
                e = e.wrapping_sub(0x10);
                if !more {
                    break;
                }
            }
        }
        ssx3_game_mem::delete::call_ea_mem_free_a(c, args.wrapping_sub(0x10))?;
    }
    // delete[] m_Regs
    let regs = rd32(c, vm);
    if regs != 0 {
        let count = rd32(c, regs.wrapping_sub(0x10));
        let end = regs.wrapping_add(count.wrapping_mul(V_SIZE));
        if regs != end {
            let mut e = end.wrapping_sub(V_SIZE);
            loop {
                call_register_dtor(c, e, 0)?;
                let more = rd32(c, vm) != e;
                e = e.wrapping_sub(V_SIZE);
                if !more {
                    break;
                }
            }
        }
        let block = rd32(c, vm).wrapping_sub(0x10);
        ssx3_game_mem::delete::call_ea_mem_free_a(c, block)?;
    }
    Ok(())
}

// --- List n6-luno-2: lookups, clear/read, add, the call entry, the static tables. -----------

/// The words `LunoVM_StaticInitDestroy(1, 0xffff)` stores, in the old body's order: the 56
/// built-in `sV4` constants (three float words and a zero) at `0x4c8d18..0x4c9088`, then the
/// nil value (`gLunoNil`: word 0 and type 0). The float words are the old body's `gp`-relative
/// loads (`.lit4` of the image), taken from `SLUS_207.72`.
const STATIC_INIT_WORDS: [(u32, u32); 226] = [
    (0x004c8d28, 0x3effeeb3),
    (0x004c8d38, 0x3e04a01b),
    (0x004c8d48, 0x3e65a6c6),
    (0x004c8d54, 0x39d349bf),
    (0x004c8d58, 0x3eee2fbe),
    (0x004c8d68, 0x3e36323c),
    (0x004c8d78, 0x3ee1e18f),
    (0x004c8d84, 0x3ee1309c),
    (0x004c8d88, 0x3f004157),
    (0x004c8d98, 0x3e8dc24c),
    (0x004c8d18, 0x3f800000),
    (0x004c8d24, 0x3f000000),
    (0x004c8d34, 0x00000000),
    (0x004c8d44, 0x00000000),
    (0x004c8d4c, 0x3f70b2fb),
    (0x004c8d50, 0x3f0ae1ac),
    (0x004c8d5c, 0x3ea4b685),
    (0x004c8d60, 0x3f7e8d54),
    (0x004c8d64, 0x00000000),
    (0x004c8d74, 0x00000000),
    (0x004c8d7c, 0x3ed3e8de),
    (0x004c8d80, 0x3ea46aa1),
    (0x004c8d8c, 0x3e7e75bc),
    (0x004c8d94, 0x3f800000),
    (0x004c8d1c, 0x3f800000),
    (0x004c8d20, 0x3f800000),
    (0x004c8d2c, 0x3f800000),
    (0x004c8d30, 0x3f800000),
    (0x004c8d3c, 0x3f800000),
    (0x004c8d40, 0x3f800000),
    (0x004c8d6c, 0x3f800000),
    (0x004c8d70, 0x3f800000),
    (0x004c8d90, 0x3f800000),
    (0x004c8d9c, 0x3f23ba56),
    (0x004c8da8, 0x3f64c5da),
    (0x004c8db4, 0x3f5e6517),
    (0x004c8de4, 0x3f0ccccd),
    (0x004c8da0, 0x3e0975f3),
    (0x004c8da4, 0x00000000),
    (0x004c8dac, 0x3f06bead),
    (0x004c8db0, 0x3f01512f),
    (0x004c8db8, 0x3f800000),
    (0x004c8dc4, 0x3f800000),
    (0x004c8dc8, 0x3f800000),
    (0x004c8dd4, 0x00000000),
    (0x004c8dd8, 0x3f800000),
    (0x004c8de0, 0x3f08f5c3),
    (0x004c8de8, 0x3f800000),
    (0x004c8df4, 0x3f800000),
    (0x004c8df8, 0x3f800000),
    (0x004c8e04, 0x3f800000),
    (0x004c8e08, 0x3f800000),
    (0x004c8e14, 0x00000000),
    (0x004c8e18, 0x3f800000),
    (0x004c8dbc, 0x3f800000),
    (0x004c8dc0, 0x3f800000),
    (0x004c8dcc, 0x00000000),
    (0x004c8dd0, 0x00000000),
    (0x004c8ddc, 0x3f0ccccd),
    (0x004c8dec, 0x3f800000),
    (0x004c8df0, 0x3f800000),
    (0x004c8dfc, 0x3f800000),
    (0x004c8e00, 0x3f800000),
    (0x004c8e0c, 0x00000000),
    (0x004c8e10, 0x00000000),
    (0x004c8e1c, 0x00000000),
    (0x004c8e20, 0x00000000),
    (0x004c8e24, 0x00000000),
    (0x004c8e64, 0x3f000000),
    (0x004c8e74, 0x3d233376),
    (0x004c8e88, 0x3f7d198b),
    (0x004c8e28, 0x3f800000),
    (0x004c8e34, 0x3f800000),
    (0x004c8e38, 0x3f800000),
    (0x004c8e44, 0x3f000000),
    (0x004c8e48, 0x3f800000),
    (0x004c8e54, 0x3f000000),
    (0x004c8e58, 0x3f800000),
    (0x004c8e68, 0x3f800000),
    (0x004c8e6c, 0x3f48665e),
    (0x004c8e70, 0x3d7ccd10),
    (0x004c8e78, 0x3f800000),
    (0x004c8e80, 0x3f4c7fdc),
    (0x004c8e84, 0x00000000),
    (0x004c8e8c, 0x3f6c4d01),
    (0x004c8e90, 0x3eafad08),
    (0x004c8e94, 0x00000000),
    (0x004c8e98, 0x3f800000),
    (0x004c8ea4, 0x3f800000),
    (0x004c8ea8, 0x3f800000),
    (0x004c8e2c, 0x3f800000),
    (0x004c8e30, 0x3f800000),
    (0x004c8e3c, 0x3f000000),
    (0x004c8e40, 0x3f800000),
    (0x004c8e4c, 0x3f000000),
    (0x004c8e50, 0x3f800000),
    (0x004c8e5c, 0x3f000000),
    (0x004c8e60, 0x3f800000),
    (0x004c8e7c, 0x3f800000),
    (0x004c8e9c, 0x3f800000),
    (0x004c8ea0, 0x3f800000),
    (0x004c8eac, 0x3f800000),
    (0x004c8ed4, 0x3d266666),
    (0x004c8ef4, 0x3eb5332b),
    (0x004c8eb0, 0x3f4c3255),
    (0x004c8eb4, 0x00000000),
    (0x004c8eb8, 0x3f800000),
    (0x004c8ec0, 0x3eaf0004),
    (0x004c8ebc, 0x3f6c19b1),
    (0x004c8ec4, 0x00000000),
    (0x004c8ec8, 0x3f800000),
    (0x004c8ecc, 0x3f48e64b),
    (0x004c8ed0, 0x3d780022),
    (0x004c8ed8, 0x3f800000),
    (0x004c8ee0, 0x3ee66666),
    (0x004c8ee4, 0x3f800000),
    (0x004c8ee8, 0x3f800000),
    (0x004c8eec, 0x3ea80022),
    (0x004c8ef8, 0x3f800000),
    (0x004c8f04, 0x3f800000),
    (0x004c8f08, 0x3f800000),
    (0x004c8f14, 0x3f800000),
    (0x004c8f18, 0x3f800000),
    (0x004c8f1c, 0x3f5c800f),
    (0x004c8f20, 0x3ec332f0),
    (0x004c8f24, 0x00000000),
    (0x004c8f28, 0x3f800000),
    (0x004c8edc, 0x3f4ccccd),
    (0x004c8ef0, 0x3f800000),
    (0x004c8efc, 0x3f800000),
    (0x004c8f00, 0x3f800000),
    (0x004c8f0c, 0x3f800000),
    (0x004c8f10, 0x3f800000),
    (0x004c8f2c, 0x3f800000),
    (0x004c8f30, 0x3f800000),
    (0x004c8f34, 0x3f800000),
    (0x004c8f68, 0x3f336178),
    (0x004c8f84, 0x3d29d51b),
    (0x004c8f94, 0x3eb4a255),
    (0x004c8fb4, 0x3efbccd1),
    (0x004c8f38, 0x3f800000),
    (0x004c8f3c, 0x3ea61cbd),
    (0x004c8f44, 0x00000000),
    (0x004c8f48, 0x3f800000),
    (0x004c8f54, 0x3f800000),
    (0x004c8f58, 0x3f800000),
    (0x004c8f64, 0x00000000),
    (0x004c8f74, 0x00000000),
    (0x004c8f78, 0x3f800000),
    (0x004c8f7c, 0x3f48690e),
    (0x004c8f80, 0x3d7b84dc),
    (0x004c8f88, 0x3f800000),
    (0x004c8f8c, 0x3ea65626),
    (0x004c8f98, 0x3f800000),
    (0x004c8fa0, 0x3f4c386d),
    (0x004c8fa4, 0x00000000),
    (0x004c8fa8, 0x3f800000),
    (0x004c8fac, 0x3efcccab),
    (0x004c8fb8, 0x3f800000),
    (0x004c8f40, 0x3f800000),
    (0x004c8f4c, 0x3f800000),
    (0x004c8f50, 0x3f800000),
    (0x004c8f5c, 0x3f800000),
    (0x004c8f60, 0x00000000),
    (0x004c8f6c, 0x00000000),
    (0x004c8f70, 0x00000000),
    (0x004c8f90, 0x3f800000),
    (0x004c8f9c, 0x3f800000),
    (0x004c8fb0, 0x3f800000),
    (0x004c8fbc, 0x3f800000),
    (0x004c8fd4, 0x3f4ccccd),
    (0x004c9014, 0x3eb53309),
    (0x004c9024, 0x3d1fbe77),
    (0x004c8fc4, 0x3f800000),
    (0x004c8fc8, 0x3f800000),
    (0x004c8fd8, 0x3f800000),
    (0x004c8fe4, 0x00000000),
    (0x004c8fe8, 0x3f800000),
    (0x004c8ff4, 0x00000000),
    (0x004c8ff8, 0x3f800000),
    (0x004c9004, 0x00000000),
    (0x004c9008, 0x3f800000),
    (0x004c900c, 0x3ea7995f),
    (0x004c9018, 0x3f800000),
    (0x004c9020, 0x3d79db23),
    (0x004c9028, 0x3f800000),
    (0x004c9030, 0x3f4cccab),
    (0x004c9034, 0x00000000),
    (0x004c9038, 0x3f800000),
    (0x004c903c, 0x3f757ffa),
    (0x004c9040, 0x3f1d47f1),
    (0x004c8fc0, 0x3f800000),
    (0x004c8fcc, 0x3f4ccccd),
    (0x004c8fd0, 0x3f800000),
    (0x004c8fdc, 0x3f800000),
    (0x004c8fe0, 0x00000000),
    (0x004c8fec, 0x3f800000),
    (0x004c8ff0, 0x00000000),
    (0x004c8ffc, 0x3f800000),
    (0x004c9000, 0x00000000),
    (0x004c9010, 0x3f800000),
    (0x004c901c, 0x3f800000),
    (0x004c902c, 0x3f800000),
    (0x004c9044, 0x00000000),
    (0x004c9064, 0x3c8fffbd),
    (0x004c9074, 0x3d219978),
    (0x004c9048, 0x3f800000),
    (0x004c904c, 0x3f6db329),
    (0x004c9050, 0x3eae1262),
    (0x004c9054, 0x00000000),
    (0x004c9058, 0x3f800000),
    (0x004c905c, 0x3f5fb2ff),
    (0x004c9060, 0x3e7f4cf5),
    (0x004c9068, 0x3f800000),
    (0x004c906c, 0x3f48ccbc),
    (0x004c9070, 0x3d7b3312),
    (0x004c9078, 0x3f800000),
    (0x004c9084, 0x00000000),
    (0x004c9088, 0x3f800000),
    (0x004c908c, 0x3f800000),
    (0x004c9094, 0x00000000),
    (0x004c90a0, 0x00000000),
    (0x004c9098, 0x00000000),
    (0x004c907c, 0x00000000),
    (0x004c9080, 0x3f800000),
    (0x004c9090, 0x00000000),
];

/// `void LunoVM_StaticInitDestroy(int initialize, uint priority)` (0x225de8): acts only for
/// `priority == 0xffff`. With `initialize` it writes the built-in constants and the nil value;
/// without, it destroys the nil value (`LunoVMRegister_dtor(gLunoNil, 2)`).
pub fn static_init_destroy(c: &mut Cpu, initialize: u32, priority: u32) -> R<()> {
    if priority != 0xffff {
        return Ok(());
    }
    if initialize != 0 {
        for &(addr, word) in STATIC_INIT_WORDS.iter() {
            wr32(c, addr, word);
        }
    } else {
        call_register_dtor(c, NIL, 2)?;
    }
    Ok(())
}

/// `void LunoVM_GlobalCtors(void)` (0x2267f0): `LunoVM_StaticInitDestroy(1, 0xffff)`.
pub fn global_ctors(c: &mut Cpu) -> R<()> {
    call_static_init_destroy(c, 1, 0xffff)?;
    Ok(())
}

/// `void LunoVM_GlobalDtors(void)` (0x226810): `LunoVM_StaticInitDestroy(0, 0xffff)`.
pub fn global_dtors(c: &mut Cpu) -> R<()> {
    call_static_init_destroy(c, 0, 0xffff)?;
    Ok(())
}

/// `int LunoVM_ReturnZero(void)` (0x2224a0).
pub fn return_zero() -> u32 {
    0
}

/// `cLunoVar* cLunoTable_Find(cLunoTable* self, cLunoVar* key)` (0x225248): the bucket is
/// `nodes[key.word0 % modulus]`; a bucket whose value is nil ends the search, otherwise the
/// chain is walked for a node with an equal key ([`key_equals`]). The node's value slot, or
/// `gLunoNil`.
pub fn table_find(c: &mut Cpu, this: u32, key: u32) -> u32 {
    let table = rd32(c, this);
    let word = rd32(c, key);
    let mut node = table_at(c, table).bucket_node(word);
    if rd32(c, node.wrapping_add(ND_VALUE_TYPE)) == 0 {
        return NIL;
    }
    loop {
        if key_equals(c, node, key) {
            return node.wrapping_add(ND_VALUE);
        }
        node = rd32(c, node.wrapping_add(ND_NEXT));
        if node == 0 {
            return NIL;
        }
    }
}

/// `cLunoVar* cLunoTable_FindInt(cLunoTable* self, int key)` (0x2250e0): the lookup of an
/// integer key, which the old body builds as a temporary id value (type 3, word `key`, made
/// with `LunoVMRegister_AsId`, destroyed after each comparison): a node matches when it is an
/// id with the same word. Returns the node's value slot or `gLunoNil`.
pub fn table_find_int(c: &mut Cpu, this: u32, key: u32) -> R<u32> {
    let table = rd32(c, this);
    let mut node = table_at(c, table).bucket_node(key);
    if rd32(c, node.wrapping_add(ND_VALUE_TYPE)) == 0 {
        return Ok(NIL);
    }
    lend(c, 0x10, |c, tmp| {
        loop {
            wr32(c, tmp.wrapping_add(V_TYPE), T_ID);
            let slot = call_pass_through_226620(c, tmp)?;
            wr32(c, slot, key);
            let tmp_type = rd32(c, tmp.wrapping_add(V_TYPE));
            let node_type = rd32(c, node.wrapping_add(V_TYPE));
            let hit = tmp_type == node_type && rd32(c, node) == rd32(c, tmp);
            call_register_dtor(c, tmp, 2)?;
            if hit {
                return Ok(node.wrapping_add(ND_VALUE));
            }
            node = rd32(c, node.wrapping_add(ND_NEXT));
            if node == 0 {
                return Ok(NIL);
            }
        }
    })
}

/// The live nodes of the table behind the reference `this` are destroyed last to first (each
/// through its vtable, flags 0) and their block (count word 0x10 before the nodes) is freed;
/// nothing for a table without a node block.
fn free_nodes(c: &mut Cpu, this: u32) -> R<()> {
    let table = rd32(c, this);
    let nodes = table_at(c, table).nodes;
    if nodes == 0 {
        return Ok(());
    }
    let count = rd32(c, nodes.wrapping_sub(0x10));
    let end = nodes.wrapping_add(count << 5);
    if nodes != end {
        let mut e = end.wrapping_sub(ND_SIZE);
        loop {
            gvcall(c, e, ND_VTABLE, SLOT_DTOR, &[0])?;
            let table = rd32(c, this);
            let more = table_at(c, table).nodes != e;
            e = e.wrapping_sub(ND_SIZE);
            if !more {
                break;
            }
        }
    }
    let table = rd32(c, this);
    let block = table_at(c, table).nodes.wrapping_sub(0x10);
    ssx3_game_mem::delete::call_ea_mem_free_a(c, block)?;
    Ok(())
}

/// A node array for `modulus + 1` nodes (count word, 0x20-byte nodes cleared and given their
/// vtable word) becomes the table's `nodes`. A modulus of -1 gives an empty array.
fn alloc_nodes(c: &mut Cpu, table: u32) -> R<()> {
    let modulus = table_at(c, table).modulus;
    let count = modulus.wrapping_add(1);
    let size = (count << 5) | 0x10;
    let block =
        ssx3_game_mem::allocate::call_operator_new_named_a(c, size, NAME_NODES, FLAGS_A, 0)?;
    wr32(c, block, count);
    let nodes = block.wrapping_add(0x10);
    let mut node = nodes;
    for _ in 0..count {
        wr32(c, node.wrapping_add(ND_VTABLE), NODE_VTABLE);
        wr32(c, node.wrapping_add(8), 0);
        wr32(c, node, 0);
        wr32(c, node.wrapping_add(ND_VALUE_TYPE), 0);
        wr32(c, node.wrapping_add(ND_VALUE), 0);
        wr32(c, node.wrapping_add(ND_NEXT), 0);
        node = node.wrapping_add(ND_SIZE);
    }
    table_mut(c, table).nodes = nodes;
    Ok(())
}

/// `void cLunoTable::emptyTable(cLunoTableRef* ref)` (0x224f68): destroy the live nodes and free
/// their block, then allocate a fresh empty node array for the table's `modulus + 1` buckets.
pub fn table_clear(c: &mut Cpu, this: u32) -> R<()> {
    free_nodes(c, this)?;
    let table = rd32(c, this);
    alloc_nodes(c, table)
}

/// `void cLunoTable_Read(cLunoTableRef* self, Stream* s, void* base)` (0x2259a8): deserialise a
/// table: destroy the old nodes, read the 8-byte table header (through the stream's read slot,
/// into the table object), allocate the node array for its modulus, read the entry count and
/// `Set` every (key, value) pair read back (`LunoVMRegister_Read`; both temporaries destroyed
/// after each).
pub fn table_read(c: &mut Cpu, this: u32, stream: u32, base: u32) -> R<()> {
    free_nodes(c, this)?;
    let table = rd32(c, this);
    // The stream fills the table's first 8 bytes in guest memory: the object is written back
    // and dropped, and loaded again afterwards.
    c.release_object(table);
    gvcall(c, stream, 0, SLOT_READ, &[table, 8])?;
    let table = rd32(c, this);
    alloc_nodes(c, table)?;
    // `Set` below goes through guest calls: the table's new node array is written back first.
    c.release_object(table);
    // The entry count through a word lent to the stream, read back once.
    let count = lend(c, 0x10, |c, cnt| -> R<i32> {
        gvcall(c, stream, 0, SLOT_READ, &[cnt, 4])?;
        Ok(rd32(c, cnt) as i32)
    })?;
    if count <= 0 {
        return Ok(());
    }
    // The key at `+0`, the value at `+0x10`.
    lend(c, 0x20, |c, key| {
        let val = key.wrapping_add(0x10);
        let mut i: i32 = 0;
        loop {
            wr32(c, key.wrapping_add(V_TYPE), 0);
            wr32(c, key, 0);
            i = i.wrapping_add(1);
            call_register_read(c, key, stream, base)?;
            wr32(c, val.wrapping_add(V_TYPE), 0);
            wr32(c, val, 0);
            call_register_read(c, val, stream, base)?;
            call_table_set(c, this, key, val)?;
            call_register_dtor(c, val, 2)?;
            call_register_dtor(c, key, 2)?;
            if i >= count {
                return Ok(());
            }
        }
    })
}

/// `cLunoVar* cLunoVar::operator+(out, a, b)` (0x226628): two ints, floats or ids of one type
/// add; a float and an int add as floats (type 2), an int and a float as ints (the float
/// truncated, type 1); any other pair gives the nil value. The type word is stored, the
/// `AsInt`/`AsFloat`/`AsId` view of `out` is asked for the word's slot (a call, as the old body
/// does), then the sum goes there. Returns `out`.
pub fn register_add(c: &mut Cpu, out: u32, a: u32, b: u32) -> R<u32> {
    let a_type = rd32(c, a.wrapping_add(V_TYPE));
    let b_type = rd32(c, b.wrapping_add(V_TYPE));
    let (aw, bw) = (rd32(c, a), rd32(c, b));
    let sum = match (a_type, b_type) {
        (T_FLOAT, T_FLOAT) => Some((T_FLOAT, (FpuF32(aw) + FpuF32(bw)).0, AS_FLOAT)),
        (T_INT, T_INT) => Some((T_INT, aw.wrapping_add(bw), AS_INT)),
        (T_ID, T_ID) => Some((T_ID, aw.wrapping_add(bw), AS_ID)),
        (T_FLOAT, T_INT) => Some((
            T_FLOAT,
            (FpuF32(aw) + FpuF32::from_i32(bw as i32)).0,
            AS_FLOAT,
        )),
        (T_INT, T_FLOAT) => Some((T_INT, aw.wrapping_add(FpuF32(bw).to_i32() as u32), AS_INT)),
        _ => None,
    };
    match sum {
        Some((ty, word, view)) => {
            wr32(c, out.wrapping_add(V_TYPE), ty);
            let slot = gcall(c, view, [out])?;
            wr32(c, slot, word);
        }
        None => {
            copy8(c, out, NIL);
            let ty = rd32(c, NIL.wrapping_add(V_TYPE));
            wr32(c, out.wrapping_add(V_TYPE), ty);
        }
    }
    Ok(out)
}

/// `void LunoVM_CallWithArg(out, state, table, value, result)` (0x222648): as `LunoVM_Call`, a
/// register file for the function record of `*state` (12-byte values behind a count header,
/// all cleared) is stored in `*out`; register 0 becomes a reference to `table`, register 1 a
/// copy of `value` (a table reference counted, a function pair copied as 8 bytes, anything
/// else the plain word); then `LunoVM_Execute(out, state, result)` runs.
pub fn vm_call_with_arg(
    c: &mut Cpu,
    out: u32,
    state: u32,
    table: u32,
    value: u32,
    result: u32,
) -> R<()> {
    let script = rd32(c, state);
    let code_off = rd32(c, script.wrapping_add(4));
    let record = script.wrapping_add(code_off);
    let n = rd32(c, record.wrapping_add(8));
    let size = n.wrapping_mul(V_SIZE).wrapping_add(0x10);
    let block = ssx3_game_mem::allocate::call_operator_new_named_a(c, size, NAME_CALL, FLAGS_2, 0)?;
    let regs = block.wrapping_add(0x10);
    wr32(c, block, n);
    let mut v = regs;
    for _ in 0..n {
        wr32(c, v.wrapping_add(V_TYPE), 0);
        wr32(c, v, 0);
        v = v.wrapping_add(V_SIZE);
    }
    // Register 0: release an old table reference, then reference `table`.
    let t0 = rd32(c, regs.wrapping_add(V_TYPE));
    wr32(c, out, regs);
    if t0 == T_TABLE {
        call_table_dtor(c, regs, 2)?;
    }
    wr32(c, regs.wrapping_add(V_TYPE), 0);
    wr32(c, regs, 0);
    call_table_assign(c, regs, table)?;
    let file = rd32(c, out);
    wr32(c, regs.wrapping_add(V_TYPE), T_TABLE);
    // Register 1: a copy of `value`.
    assign_value(c, file.wrapping_add(V_SIZE), value)?;
    call_vm_execute(c, out, state, result)?;
    Ok(())
}

// --- Register adapters. ------------------------------------------------------------------------

/// Leave with `r` as the result, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`] for a function with no result.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_pass_through(c: &mut Cpu) {
    adapt(c, e_pass_through)
}

fn e_pass_through(c: &mut Cpu, a: &Args) -> Done {
    let v = pass_through(a.w(0));
    set_ret(c, v);
    Ok(icall::Out::VOID)
}

fn a_register_set_raw(c: &mut Cpu) {
    adapt(c, e_register_set_raw)
}

fn e_register_set_raw(c: &mut Cpu, a: &Args) -> Done {
    register_set_raw(c, a.w(0), a.w(1), a.w(2));
    Ok(icall::Out::VOID)
}

fn a_register_dtor(c: &mut Cpu) {
    adapt(c, e_register_dtor)
}

fn e_register_dtor(c: &mut Cpu, a: &Args) -> Done {
    register_dtor(c, a.w(0), a.w(1))?;
    Ok(icall::Out::VOID)
}

fn a_table_ctor(c: &mut Cpu) {
    adapt(c, e_table_ctor)
}

fn e_table_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(icall::Out::word(table_ctor(c, a.w(0), a.w(1))?))
}

fn a_table_free_data(c: &mut Cpu) {
    adapt(c, e_table_free_data)
}

fn e_table_free_data(c: &mut Cpu, a: &Args) -> Done {
    table_free_data(c, a.w(0))?;
    Ok(icall::Out::VOID)
}

fn a_table_entry_dtor(c: &mut Cpu) {
    adapt(c, e_table_entry_dtor)
}

fn e_table_entry_dtor(c: &mut Cpu, a: &Args) -> Done {
    table_entry_dtor(c, a.w(0), a.w(1))?;
    Ok(icall::Out::VOID)
}

fn a_luno_table_dtor(c: &mut Cpu) {
    adapt(c, e_luno_table_dtor)
}

fn e_luno_table_dtor(c: &mut Cpu, a: &Args) -> Done {
    luno_table_dtor(c, a.w(0), a.w(1))?;
    Ok(icall::Out::VOID)
}

fn a_table_dtor(c: &mut Cpu) {
    adapt(c, e_table_dtor)
}

fn e_table_dtor(c: &mut Cpu, a: &Args) -> Done {
    table_dtor(c, a.w(0), a.w(1))?;
    Ok(icall::Out::VOID)
}

fn a_table_assign(c: &mut Cpu) {
    adapt(c, e_table_assign)
}

fn e_table_assign(c: &mut Cpu, a: &Args) -> Done {
    Ok(icall::Out::word(table_assign(c, a.w(0), a.w(1))?))
}

fn a_table_alloc(c: &mut Cpu) {
    adapt(c, e_table_alloc)
}

fn e_table_alloc(c: &mut Cpu, a: &Args) -> Done {
    Ok(icall::Out::word(table_alloc(c, a.w(0), a.w(1))?))
}

fn a_table_set(c: &mut Cpu) {
    adapt(c, e_table_set)
}

fn e_table_set(c: &mut Cpu, a: &Args) -> Done {
    table_set(c, a.w(0), a.w(1), a.w(2))?;
    Ok(icall::Out::VOID)
}

fn a_register_write_ptr(c: &mut Cpu) {
    adapt(c, e_register_write_ptr)
}

fn e_register_write_ptr(c: &mut Cpu, a: &Args) -> Done {
    register_write_ptr(c, a.w(0), a.w(1), a.w(2))?;
    Ok(icall::Out::VOID)
}

fn a_register_read_ptr(c: &mut Cpu) {
    adapt(c, e_register_read_ptr)
}

fn e_register_read_ptr(c: &mut Cpu, a: &Args) -> Done {
    register_read_ptr(c, a.w(0), a.w(1), a.w(2))?;
    Ok(icall::Out::VOID)
}

fn a_register_read(c: &mut Cpu) {
    adapt(c, e_register_read)
}

fn e_register_read(c: &mut Cpu, a: &Args) -> Done {
    register_read(c, a.w(0), a.w(1), a.w(2))?;
    Ok(icall::Out::VOID)
}

fn a_register_write(c: &mut Cpu) {
    adapt(c, e_register_write)
}

fn e_register_write(c: &mut Cpu, a: &Args) -> Done {
    register_write(c, a.w(0), a.w(1), a.w(2))?;
    Ok(icall::Out::VOID)
}

fn a_table_write(c: &mut Cpu) {
    adapt(c, e_table_write)
}

fn e_table_write(c: &mut Cpu, a: &Args) -> Done {
    table_write(c, a.w(0), a.w(1), a.w(2))?;
    Ok(icall::Out::VOID)
}

fn a_vm_call(c: &mut Cpu) {
    adapt(c, e_vm_call)
}

fn e_vm_call(c: &mut Cpu, a: &Args) -> Done {
    vm_call(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(icall::Out::VOID)
}

fn a_vm_execute(c: &mut Cpu) {
    adapt(c, e_vm_execute)
}

fn e_vm_execute(c: &mut Cpu, a: &Args) -> Done {
    vm_execute(c, a.w(0), a.w(1), a.w(2))?;
    Ok(icall::Out::VOID)
}

fn a_table_find(c: &mut Cpu) {
    adapt(c, e_table_find)
}

fn e_table_find(c: &mut Cpu, a: &Args) -> Done {
    Ok(icall::Out::word(table_find(c, a.w(0), a.w(1))))
}

fn a_return_zero(c: &mut Cpu) {
    adapt(c, e_return_zero)
}

fn e_return_zero(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, return_zero());
    Ok(icall::Out::VOID)
}

fn a_static_init_destroy(c: &mut Cpu) {
    adapt(c, e_static_init_destroy)
}

fn e_static_init_destroy(c: &mut Cpu, a: &Args) -> Done {
    static_init_destroy(c, a.w(0), a.w(1))?;
    Ok(icall::Out::VOID)
}

fn a_global_ctors(c: &mut Cpu) {
    adapt(c, e_global_ctors)
}

fn e_global_ctors(c: &mut Cpu, _: &Args) -> Done {
    global_ctors(c)?;
    Ok(icall::Out::VOID)
}

fn a_global_dtors(c: &mut Cpu) {
    adapt(c, e_global_dtors)
}

fn e_global_dtors(c: &mut Cpu, _: &Args) -> Done {
    global_dtors(c)?;
    Ok(icall::Out::VOID)
}

fn a_table_clear(c: &mut Cpu) {
    adapt(c, e_table_clear)
}

fn e_table_clear(c: &mut Cpu, a: &Args) -> Done {
    table_clear(c, a.w(0))?;
    Ok(icall::Out::VOID)
}

fn a_table_find_int(c: &mut Cpu) {
    adapt(c, e_table_find_int)
}

fn e_table_find_int(c: &mut Cpu, a: &Args) -> Done {
    Ok(icall::Out::word(table_find_int(c, a.w(0), a.w(1))?))
}

fn a_table_read(c: &mut Cpu) {
    adapt(c, e_table_read)
}

fn e_table_read(c: &mut Cpu, a: &Args) -> Done {
    table_read(c, a.w(0), a.w(1), a.w(2))?;
    Ok(icall::Out::VOID)
}

fn a_register_add(c: &mut Cpu) {
    adapt(c, e_register_add)
}

fn e_register_add(c: &mut Cpu, a: &Args) -> Done {
    Ok(icall::Out::word(register_add(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_vm_call_with_arg(c: &mut Cpu) {
    adapt(c, e_vm_call_with_arg)
}

fn e_vm_call_with_arg(c: &mut Cpu, a: &Args) -> Done {
    vm_call_with_arg(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4))?;
    Ok(icall::Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// LunoVM_PassThrough called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pass_through_2224a8(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002224a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_pass_through)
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
        let v = pass_through(x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LunoVM_Execute called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vm_execute(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002227d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vm_execute)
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
        let r = vm_execute(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LunoVMRegister_WritePtr called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_register_write_ptr(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00224c00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_register_write_ptr)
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
        let r = register_write_ptr(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LunoVMRegister_ReadPtr called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_register_read_ptr(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00224c78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_register_read_ptr)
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
        let r = register_read_ptr(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LunoTable_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_luno_table_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00224d00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_luno_table_dtor)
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
        let r = luno_table_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cLunoTable_FreeData called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_table_free_data(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00224f30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_table_free_data)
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
        let r = table_free_data(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cLunoTable_Find called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_table_find(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00225248;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_table_find)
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
        let v = table_find(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cLunoTable_Set called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_table_set(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00225338;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_table_set)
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
        let r = table_set(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cLunoTable_Write called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_table_write(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002257e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_table_write)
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
        let r = table_write(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cLunoTable_Read called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_table_read(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002259a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_table_read)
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
        let r = table_read(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LunoVMRegister_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_register_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00225b90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_register_dtor)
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
        let r = register_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LunoVMRegister_Write called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_register_write(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00225be8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_register_write)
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
        let r = register_write(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LunoVMRegister_Read called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_register_read(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00225ca0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_register_read)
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
        let r = register_read(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LunoVM_StaticInitDestroy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_static_init_destroy(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00225de8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_static_init_destroy)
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
        let r = static_init_destroy(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LunoVMRegister_SetRaw called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_register_set_raw(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00226600;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_register_set_raw)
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
        register_set_raw(c, x0, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LunoVMRegister_AsInt called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pass_through_226610(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00226610;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_pass_through)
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
        let v = pass_through(x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LunoVMRegister_AsFloat called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pass_through_226618(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00226618;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_pass_through)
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
        let v = pass_through(x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LunoVMRegister_AsId called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pass_through_226620(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00226620;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_pass_through)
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
        let v = pass_through(x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LunoVMRegister_Add called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_register_add(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00226628;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_register_add)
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
        let r = register_add(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LunoVM_Call called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vm_call(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002224b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vm_call)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = vm_call(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cLunoTable_Clear called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_table_clear(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00224f68;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_table_clear)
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
        let r = table_clear(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// LunoVM_CallWithArg called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_vm_call_with_arg(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00222648;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_vm_call_with_arg)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = vm_call_with_arg(c, x0, x1, x2, x3, x4);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cLunoTable_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_table_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00224da0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_table_ctor)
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
        let r = table_ctor(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cLunoTable_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_table_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00224df0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_table_dtor)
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
        let r = table_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cLunoTable_Alloc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_table_alloc(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00224e50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_table_alloc)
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
        let r = table_alloc(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cLunoTable_Assign called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_table_assign(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00225068;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_table_assign)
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
        let r = table_assign(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0022_24a8, a_pass_through, "LunoVM_PassThrough"),
    (0x0022_4c78, a_register_read_ptr, "LunoVMRegister_ReadPtr"),
    (0x0022_4d00, a_luno_table_dtor, "LunoTable_dtor"),
    (0x0022_4da0, a_table_ctor, "cLunoTable_ctor"),
    (0x0022_4f30, a_table_free_data, "cLunoTable_FreeData"),
    (0x0022_5b90, a_register_dtor, "LunoVMRegister_dtor"),
    (0x0022_5ca0, a_register_read, "LunoVMRegister_Read"),
    (0x0022_6600, a_register_set_raw, "LunoVMRegister_SetRaw"),
    (0x0022_6610, a_pass_through, "LunoVMRegister_AsInt"),
    (0x0022_6618, a_pass_through, "LunoVMRegister_AsFloat"),
    (0x0022_6768, a_table_entry_dtor, "cLunoTableEntry_dtor"),
    (0x0022_24b8, a_vm_call, "LunoVM_Call"),
    (0x0022_5068, a_table_assign, "cLunoTable_Assign"),
    (0x0022_57e0, a_table_write, "cLunoTable_Write"),
    (0x0022_5be8, a_register_write, "LunoVMRegister_Write"),
    (0x0022_4c00, a_register_write_ptr, "LunoVMRegister_WritePtr"),
    (0x0022_4df0, a_table_dtor, "cLunoTable_dtor"),
    (0x0022_27d0, a_vm_execute, "LunoVM_Execute"),
    (0x0022_5338, a_table_set, "cLunoTable_Set"),
    (0x0022_4e50, a_table_alloc, "cLunoTable_Alloc"),
    (0x0022_5248, a_table_find, "cLunoTable_Find"),
    (0x0022_6620, a_pass_through, "LunoVMRegister_AsId"),
    (
        0x0022_5de8,
        a_static_init_destroy,
        "LunoVM_StaticInitDestroy",
    ),
    (0x0022_67f0, a_global_ctors, "LunoVM_GlobalCtors"),
    (0x0022_6810, a_global_dtors, "LunoVM_GlobalDtors"),
    (0x0022_4f68, a_table_clear, "cLunoTable_Clear"),
    (0x0022_50e0, a_table_find_int, "cLunoTable_FindInt"),
    (0x0022_59a8, a_table_read, "cLunoTable_Read"),
    (0x0022_6628, a_register_add, "LunoVMRegister_Add"),
    (0x0022_2648, a_vm_call_with_arg, "LunoVM_CallWithArg"),
    (0x0022_24a0, a_return_zero, "LunoVM_ReturnZero"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook};
    use crate::difftest::{DATA, Rng, elf_image};

    const SEEDS: u32 = 200;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x3000;
    /// Gate of the fake allocator (and of the `cLunoTable_Read` fake), the bump pointer, the
    /// heap the fake allocator hands out.
    const GATE: u32 = DATA + 0x5000;
    const NEXT: u32 = DATA + 0x5004;
    const GATE_READ: u32 = DATA + 0x5008;
    const MAGIC: u32 = 0x1a40_0001;
    const HEAP: u32 = DATA + 0x20_0000;
    /// The entry vtable the node blocks use (slot 1 is a fake).
    const VT: u32 = DATA + 0x3800;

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

    fn put16(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write16(a, v as u16);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick_of(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// The stack window both frames live in, filled with one value (the words the old body reads
    /// but never writes then agree, whatever the frame layout).
    fn stack(c: &mut Cpu, k: u32) {
        let sp = crate::difftest::SP;
        let mut a = sp - 0x800;
        while a < sp {
            c.bus.write32(a, k);
            a += 4;
        }
    }

    // --- The fake allocator (gated by `GATE`): a bump pointer, frees that do nothing. --------

    macro_rules! fake_alloc {
        ($name:ident, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                let size = c.g[A0][0] as u32;
                let p = c.bus.read32(NEXT);
                c.bus.write32(NEXT, p + ((size + 0xf) & !0xf));
                c.g[V0][0] = sx(p);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    macro_rules! fake_free {
        ($name:ident, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                c.g[V0][0] = 0;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    fake_alloc!(
        fake_alloc_named,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_alloc!(
        fake_new_named,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_free!(fake_delete, ssx3_game_base::difftest::fakes::deleted_body);
    fake_free!(fake_mem_free, ssx3_game_base::difftest::fakes::deleted_body);

    /// `cLunoTable_Read`, answered 0 and logged while `GATE_READ` is on.
    fn fake_table_read(c: &mut Cpu) {
        if c.bus.read32(GATE_READ) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        let slots: [(u32, fn(&mut Cpu)); 5] = [
            (0x0031_7d70, fake_alloc_named),
            (0x0031_7e30, fake_new_named),
            (0x0031_7e50, fake_delete),
            (0x0031_7e98, fake_mem_free),
            (0x0022_59a8, fake_table_read),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(NEXT, HEAP);
        c.bus.write32(GATE_READ, 0);
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`) with the
    /// game image loaded, the fake allocator on and a zeroed stack, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x1a40_0000 ^ entry as u64, 0);
                elf_image(c);
                arm(c);
                stack(c, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Build with installed tables even on replay. Publish and release their
    /// fields before the fixture edits the same memory by address.
    fn setup_call(c: &mut Cpu, f: fn(&mut Cpu), entry: u32, a: &[u32]) {
        let (ra, pc) = (c.g[RA][0], c.pc);
        args(c, a);
        c.g[RA][0] = crate::difftest::RA as u64;
        c.pc = entry;
        f(c);
        c.flush_objects();
        c.forget_objects(0, u32::MAX);
        c.g[RA][0] = ra;
        c.pc = pc;
    }

    /// A table reference at `at`, built by the real constructor over the fake allocator.
    fn make_table(c: &mut Cpu, at: u32, n: u32) -> u32 {
        setup_call(c, a_table_ctor, 0x0022_4da0, &[at, n]);
        c.bus.read32(at)
    }

    /// `table[key] = val` through the real `cLunoTable_Set`.
    fn setup_set(c: &mut Cpu, tref: u32, key: [u32; 3], val: [u32; 3]) {
        let (k, v) = (DATA + 0x7f80, DATA + 0x7f90);
        for i in 0..3 {
            put32(c, k + 4 * i as u32, key[i]);
            put32(c, v + 4 * i as u32, val[i]);
        }
        setup_call(c, a_table_set, 0x0022_5338, &[tref, k, v]);
    }

    /// A table object at `at` with the given refcount and node block (modulus 0x1f).
    fn table_obj(c: &mut Cpu, at: u32, refs: u32, nodes: u32) {
        put32(c, at + TB_REFCOUNT, refs);
        put32(c, at + TB_MODULUS, 0x1f);
        put32(c, at + TB_NODES, nodes);
    }

    /// A node block at `block` of `n` entries whose vtable (slot 1) is a fake.
    fn node_block(c: &mut Cpu, block: u32, n: u32) -> u32 {
        put32(c, block, n);
        put16(c, VT + 8, 0);
        put32(c, VT + 0xc, FAKE + 0x20);
        for i in 0..n {
            put32(c, block + 0x10 + ND_SIZE * i + ND_VTABLE, VT);
        }
        block + 0x10
    }

    /// A stream object at `at`: write slot 1 and read slot 2 are fakes with a random `this` delta.
    fn stream(c: &mut Cpu, r: &mut Rng, at: u32) -> u32 {
        let vt = at + 0x100;
        put32(c, at, vt);
        for (slot, f) in [(8u32, FAKE), (0x10, FAKE + 0x10)] {
            put16(c, vt + slot, pick_of(r, &[0, 4, 0xfff8]));
            put32(c, vt + slot + 4, f);
        }
        at
    }

    // --- The small value functions. ---------------------------------------------------------

    /// Random words; the same word comes back.
    #[test]
    fn pass_through_boundary() {
        store_v0!(t, a_pass_through);
        run(t, 0x0022_24a8, 40, &|c, r, _| args(c, &[r.next_u32()]));
    }

    #[test]
    fn as_int_boundary() {
        store_v0!(t, a_pass_through);
        run(t, 0x0022_6610, 40, &|c, r, _| args(c, &[r.next_u32()]));
    }

    #[test]
    fn as_float_boundary() {
        store_v0!(t, a_pass_through);
        run(t, 0x0022_6618, 40, &|c, r, _| args(c, &[r.next_u32()]));
    }

    /// Random value and tag stored in a register object.
    #[test]
    fn register_set_raw_boundary() {
        run(a_register_set_raw, 0x0022_6600, 40, &|c, r, _| {
            args(c, &[DATA + 0x100, r.next_u32(), r.next_u32()])
        });
    }

    /// A table reference (refcount 1, 2 or 5: the last one frees through the real
    /// `cLunoTable_FreeData`, with no or some nodes) or another type, with the delete flag on
    /// and off.
    #[test]
    fn register_dtor_boundary() {
        run(a_register_dtor, 0x0022_5b90, SEEDS, &|c, r, seed| {
            let this = DATA + 0x100;
            let table = DATA + 0x400;
            put32(c, this + V_TYPE, pick_of(r, &[4, 4, 4, 0, 1, 2, 5]));
            put32(c, this, table);
            let nodes = if seed % 2 == 0 {
                0
            } else {
                node_block(c, DATA + 0x600, seed % 4)
            };
            table_obj(c, table, pick_of(r, &[1, 1, 2, 5]), nodes);
            args(c, &[this, seed % 4]);
        });
    }

    /// The constructor over the fake allocator: 0 to 7 nodes.
    #[test]
    fn table_ctor_boundary() {
        store_v0!(t, a_table_ctor);
        run(t, 0x0022_4da0, 40, &|c, _, seed| {
            args(c, &[DATA + 0x200, seed % 8]);
        });
    }

    /// The allocator: 0 to 7 nodes, the table pointer saved in a reference.
    #[test]
    fn table_alloc_boundary() {
        store_v0!(t, a_table_alloc);
        run(t, 0x0022_4e50, 40, &|c, _, seed| {
            args(c, &[DATA + 0x200, seed % 8]);
        });
    }

    /// No table, or one with no nodes and with 0 to 3 (the real `LunoTable_dtor`).
    #[test]
    fn table_free_data_boundary() {
        run(a_table_free_data, 0x0022_4f30, SEEDS, &|c, _, seed| {
            let this = DATA + 0x400;
            if seed % 4 == 0 {
                put32(c, this, 0);
            } else {
                let table = DATA + 0x500;
                put32(c, this, table);
                let nodes = if seed % 4 == 1 {
                    0
                } else {
                    node_block(c, DATA + 0x600, seed % 4)
                };
                table_obj(c, table, 1, nodes);
            }
            args(c, &[this]);
        });
    }

    /// An entry with and without an owned child (a fake destructor through its vtable), the two
    /// embedded values of type 0/1/5 or a table reference, the delete flag on and off.
    #[test]
    fn table_entry_dtor_boundary() {
        run(a_table_entry_dtor, 0x0022_6768, SEEDS, &|c, r, seed| {
            let entry = DATA + 0x100;
            let child = DATA + 0x400;
            let table = DATA + 0x700;
            table_obj(c, table, 5, 0);
            if seed % 3 == 0 {
                put32(c, entry + ND_NEXT, 0);
            } else {
                put32(c, entry + ND_NEXT, child);
                put32(c, child + ND_VTABLE, VT);
                put16(c, VT + 8, pick_of(r, &[0, 4, 0xfff8]));
                put32(c, VT + 0xc, FAKE + 0x20);
            }
            for at in [entry, entry + ND_VALUE] {
                let ty = pick_of(r, &[0, 1, 5, 4]);
                put32(c, at + V_TYPE, ty);
                put32(c, at, if ty == 4 { table } else { r.next_u32() });
            }
            args(c, &[entry, seed % 4]);
        });
    }

    /// No nodes pointer, an empty block, and 1 to 3 nodes destroyed last to first, with the
    /// delete flag on and off.
    #[test]
    fn luno_table_dtor_boundary() {
        run(a_luno_table_dtor, 0x0022_4d00, SEEDS, &|c, _, seed| {
            let table = DATA + 0x100;
            let nodes = if seed % 5 == 0 {
                0
            } else {
                node_block(c, DATA + 0x600, seed % 4)
            };
            table_obj(c, table, 1, nodes);
            args(c, &[table, seed % 4]);
        });
    }

    /// A shared table (refcount 5) and a last reference (refcount 1: the real
    /// `cLunoTable_FreeData`), the delete flag on and off.
    #[test]
    fn table_dtor_boundary() {
        run(a_table_dtor, 0x0022_4df0, SEEDS, &|c, r, seed| {
            let this = DATA + 0x100;
            let table = DATA + 0x400;
            put32(c, this, table);
            let nodes = if seed % 3 == 0 {
                0
            } else {
                node_block(c, DATA + 0x600, seed % 3)
            };
            table_obj(c, table, pick_of(r, &[1, 1, 2, 5]), nodes);
            args(c, &[this, seed % 4]);
        });
    }

    /// The same table, no old table, an old reference that stays alive and one whose last
    /// reference is dropped (the real `cLunoTable_FreeData`); the result is `self`.
    #[test]
    fn table_assign_boundary() {
        const SELF: u32 = DATA + 0x400;
        const OTHER: u32 = DATA + 0x440;
        const OLD: u32 = DATA + 0x800;
        const NEW: u32 = DATA + 0x900;
        store_v0!(t, a_table_assign);
        run(t, 0x0022_5068, SEEDS, &|c, r, seed| {
            put32(c, NEW + TB_REFCOUNT, r.next_u32() % 50);
            put32(c, OTHER, NEW);
            match seed % 4 {
                0 => put32(c, SELF, NEW),
                1 => put32(c, SELF, 0),
                2 => {
                    put32(c, SELF, OLD);
                    put32(c, OLD + TB_REFCOUNT, 2 + r.next_u32() % 50);
                }
                _ => {
                    put32(c, SELF, OLD);
                    let nodes = node_block(c, DATA + 0x600, seed % 3);
                    table_obj(c, OLD, 1, nodes);
                }
            }
            args(c, &[SELF, OTHER]);
        });
    }

    // --- Streams. ---------------------------------------------------------------------------

    /// Random pointer pair and base; the stream's write slot is a fake.
    #[test]
    fn register_write_ptr_boundary() {
        run(a_register_write_ptr, 0x0022_4c00, SEEDS, &|c, r, _| {
            let this = DATA + 0x100;
            put32(c, this, r.next_u32());
            put32(c, this + 4, r.next_u32());
            let s = stream(c, r, DATA + 0x400);
            args(c, &[this, s, r.next_u32()]);
            stack(c, r.next_u32());
        });
    }

    /// The stream's read slot is a fake: the words come from whatever the stack holds (the same
    /// word in both frames).
    #[test]
    fn register_read_ptr_boundary() {
        run(a_register_read_ptr, 0x0022_4c78, SEEDS, &|c, r, _| {
            let this = DATA + 0x100;
            put32(c, this, r.next_u32());
            put32(c, this + 4, r.next_u32());
            let s = stream(c, r, DATA + 0x400);
            args(c, &[this, s, r.next_u32()]);
            stack(c, r.next_u32());
        });
    }

    /// The type word comes from the stack (the stream's read is a fake): 5 (a pair through the
    /// real `ReadPtr`), 4 (a table: the real constructor and assignment, `cLunoTable_Read`
    /// faked), and plain types; the old value of `self` a table reference or not.
    #[test]
    fn register_read_boundary() {
        run(a_register_read, 0x0022_5ca0, SEEDS, &|c, r, seed| {
            let this = DATA + 0x100;
            let old = DATA + 0x700;
            table_obj(c, old, 5, 0);
            let ty = pick_of(r, &[4, 4, 0, 1]);
            put32(c, this + V_TYPE, ty);
            put32(c, this, if ty == 4 { old } else { r.next_u32() });
            put32(c, this + 4, r.next_u32());
            let s = stream(c, r, DATA + 0x400);
            put32(c, GATE_READ, MAGIC);
            args(c, &[this, s, r.next_u32()]);
            stack(c, [5, 4, 1, 2, 3, 0, 7][(seed % 7) as usize]);
        });
    }

    /// Types 5 (the real `WritePtr`), 4 (the real `cLunoTable_Write` over a table with no hash
    /// part) and plain ones.
    #[test]
    fn register_write_boundary() {
        run(a_register_write, 0x0022_5be8, SEEDS, &|c, r, _| {
            let value = DATA + 0x100;
            let table = DATA + 0x700;
            let ty = pick_of(r, &[4, 5, 4, 5, 0, 1, 2, 3, 6]);
            put32(c, value + V_TYPE, ty);
            put32(c, value, if ty == 4 { table } else { r.next_u32() });
            put32(c, value + 4, r.next_u32());
            put32(c, table + TB_MODULUS, u32::MAX);
            put32(c, table + TB_NODES, DATA + 0x740);
            let s = stream(c, r, DATA + 0x400);
            args(c, &[value, s, r.next_u32()]);
        });
    }

    /// Tables without a hash part and with 1 to 4 buckets whose nodes and chains (0 to 3 links)
    /// hold nil and non-nil values of plain types and function pairs (the real `Register_Write`
    /// and `WritePtr`).
    #[test]
    fn table_write_boundary() {
        run(a_table_write, 0x0022_57e0, SEEDS, &|c, r, seed| {
            let this = DATA + 0x100;
            let table = DATA + 0x700;
            let nodes = DATA + 0x2000;
            let chain = DATA + 0x3000;
            put32(c, this, table);
            let m: u32 = [u32::MAX, 0, 1, 2, 3][(seed % 5) as usize];
            put32(c, table + TB_MODULUS, m);
            put32(c, table + TB_NODES, nodes);
            let mut next = chain;
            for i in 0..m.wrapping_add(1).min(4) {
                let node = nodes + ND_SIZE * i;
                let links = r.next_u32() % 4;
                let mut prev = node;
                for k in 0..=links {
                    // k == 0 is the bucket node itself.
                    let at = if k == 0 {
                        node
                    } else {
                        let at = next;
                        next += ND_SIZE;
                        put32(c, prev + ND_NEXT, at);
                        at
                    };
                    put32(c, at + V_TYPE, pick_of(r, &[0, 1, 2, 3]));
                    put32(c, at, r.next_u32());
                    let vt = pick_of(r, &[0, 1, 2, 3, 5]);
                    put32(c, at + ND_VALUE_TYPE, vt);
                    put32(c, at + ND_VALUE, r.next_u32());
                    put32(c, at + ND_VALUE + 4, r.next_u32());
                    put32(c, at + ND_NEXT, 0);
                    prev = at;
                }
            }
            let s = stream(c, r, DATA + 0x400);
            args(c, &[this, s, r.next_u32()]);
        });
    }

    // --- The VM entry and the table set. ----------------------------------------------------

    /// The heap's first words look like counted table references (type 4 at +4/+8, a table
    /// pointer elsewhere), so a register read past the register file looks like one.
    fn fill_heap(c: &mut Cpu, table: u32) {
        for i in 0..0x100u32 {
            let off = 4 * i;
            let v = if off % 16 == 4 || off % 16 == 8 {
                4
            } else {
                table
            };
            put32(c, HEAP + off, v);
        }
    }

    /// A script whose function record has `n` registers and no code (the interpreter returns at
    /// once and frees the register file), registers read past the file now and then, and the
    /// default value of each type.
    #[test]
    fn vm_call_boundary() {
        run(a_vm_call, 0x0022_24b8, SEEDS, &|c, r, seed| {
            let state = DATA + 0x1000;
            let script = DATA + 0x1100;
            let out = DATA + 0x1200;
            let table = DATA + 0x1800;
            let table2 = DATA + 0x1900;
            let gc_table = DATA + 0x1a00;
            for t in [table, table2, gc_table] {
                table_obj(c, t, 100, 0);
            }
            if seed % 2 == 0 {
                fill_heap(c, gc_table);
            }
            put32(c, state, script);
            put32(c, state + 4, 0);
            put32(c, script + 4, 0x10);
            put32(c, script + 0x14, 0);
            put32(c, script + 0x18, seed % 4);
            put32(c, script + 0x1c, 0);
            let arg = DATA + 0x1300;
            put32(c, arg, table);
            let (word0, ty) = match seed / 4 % 3 {
                0 => (table2, 4),
                1 => (r.next_u32(), 5),
                _ => (r.next_u32(), 2),
            };
            put32(c, NIL, word0);
            put32(c, NIL + 4, r.next_u32());
            put32(c, NIL + V_TYPE, ty);
            args(c, &[out, state, arg, DATA + 0x1400]);
        });
    }

    /// A random key and value of every type (nil keys are ignored, nil values unlink) into a
    /// table of 2 to 4 buckets, pre-filled through the real `Set` with colliding keys: empty
    /// bucket, matching bucket key, chain match (value replaced, or unlinked when nil), new
    /// node; int/float/id key equalities.
    #[test]
    fn table_set_boundary() {
        run(a_table_set, 0x0022_5338, SEEDS, &|c, r, seed| {
            let tref = DATA + 0x100;
            let other = DATA + 0x110;
            make_table(c, tref, 2 + seed % 3);
            let spare = make_table(c, other, 4);
            put32(c, spare + TB_REFCOUNT, 7);
            let word = |r: &mut Rng| {
                pick_of(
                    r,
                    &[
                        0,
                        1,
                        2,
                        3,
                        4,
                        5,
                        6,
                        7,
                        0x3f80_0000,
                        0x4000_0000,
                        0x4040_0000,
                    ],
                )
            };
            let key = |r: &mut Rng| {
                let ty = pick_of(r, &[1, 1, 2, 3, 3, 0]);
                [word(r), r.next_u32(), ty]
            };
            let val = |r: &mut Rng| {
                let ty = pick_of(r, &[0, 1, 2, 3, 4, 5, 1]);
                let w = if ty == 4 { spare } else { r.next_u32() };
                [w, r.next_u32(), ty]
            };
            for _ in 0..(r.next_u32() % 8) {
                let (k, v) = (key(r), val(r));
                setup_set(c, tref, k, v);
            }
            let (kp, vp) = (DATA + 0x300, DATA + 0x310);
            let (k, v) = (key(r), val(r));
            for i in 0..3 {
                put32(c, kp + 4 * i as u32, k[i]);
                put32(c, vp + 4 * i as u32, v[i]);
            }
            stack(c, 0);
            args(c, &[tref, kp, vp]);
        });
    }

    // --- The interpreter. -------------------------------------------------------------------

    const CODE: u32 = DATA + 0x8000;
    const NREGS: u32 = 11;
    const REGS: u32 = DATA + 0x7000;
    const VM: u32 = DATA + 0x7f00;
    const FUNC: u32 = DATA + 0x7f20;
    const RESULT: u32 = DATA + 0x7f40;

    fn op(op: u32, a: u32, b: u32, c: u32) -> u32 {
        op | a << 8 | b << 16 | c << 24
    }

    /// One random instruction (or a constant-carrying pair) at the end of `w`: forward jumps only,
    /// to at most `jlim` (and not at all when no room is left), at most four argument pushes in
    /// all (`pushes`), no C-call with arguments (the argument depth stays valid), table ops only
    /// on registers 0 and 1, destinations in registers 3 to 5 (2 stays a function pair, 6 nil;
    /// 7 to 10 belong to the loop templates).
    fn emit(r: &mut Rng, w: &mut Vec<u32>, pushes: &mut u32, jlim: u32, safe: bool) {
        let at = w.len() as u32;
        let any = |r: &mut Rng| r.next_u32() % NREGS;
        let dst = 3 + r.next_u32() % 3;
        let (b, cc) = (any(r), any(r));
        let room = jlim >= at + 2;
        let target = at + 2 + r.next_u32() % (jlim.saturating_sub(at + 2) + 1);
        // A loop body repeats: only straight-line scalar ops (no jumps, calls, tables, pushes).
        let o = if safe {
            pick_of(
                r,
                &[
                    3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 19, 20, 21, 22, 23, 30,
                    34, 35,
                ],
            )
        } else {
            r.next_u32() % 44
        };
        match o {
            0 if room => w.push(op(0, 0, 0, 0) | target << 16),
            1 | 2 if room => w.push(op(o, b, 0, 0) | target << 16),
            3..=17 => w.push(op(o, dst, b, cc)),
            18 => w.push(op(18, r.next_u32() % 2, b, cc)),
            19 | 30 | 34 | 35 => w.push(op(o, dst, b, cc)),
            20..=23 => {
                w.push(op(o, dst, 0, 0));
                w.push(if o == 23 {
                    r.edge_f32()
                } else {
                    r.next_u32() % 9
                });
            }
            24 => w.push(op(24, dst, r.next_u32() % 2, cc)),
            25 => w.push(op(25, dst, 0, 0)),
            27 => w.push(op(27, dst, pick_of(r, &[2, 2, 6]), cc)),
            28 => w.push(op(28, r.next_u32() % 2, 3 + r.next_u32() % 3, cc)),
            29 => {
                w.push(op(29, dst, 0, 0));
                w.push(1);
            }
            31 => {
                if r.next_u32() % 4 == 0 {
                    w.push(op(31, b, 0, 0));
                }
            }
            32 if *pushes < 4 => {
                *pushes += 1;
                w.push(op(32, r.next_u32() % 256, b, 0));
            }
            33 => w.push(op(33, dst, r.next_u32() % 8, 0)),
            36 if room => {
                w.push(op(36, dst, b, cc));
                w.push(target);
            }
            37..=39 if *pushes < 4 => {
                *pushes += 1;
                w.push(op(o, r.next_u32() % 256, 0, 0));
                w.push(if o == 38 {
                    r.edge_f32()
                } else {
                    r.next_u32() % 9
                });
            }
            40 | 41 if *pushes < 4 => {
                *pushes += 1;
                w.push(op(o, r.next_u32() % 256, r.next_u32() % 20, 0));
            }
            42 => {
                if r.next_u32() % 5 == 0 {
                    w.push(op(42, 0, 0, 0));
                }
            }
            _ => w.push(op(26, 0, 0, 0)),
        }
    }

    /// `reg = value` (an int through op 21, a float through op 23).
    fn load(w: &mut Vec<u32>, reg: u32, float: bool, v: i32) {
        if float {
            w.push(op(23, reg, 0, 0));
            w.push((v as f32).to_bits());
        } else {
            w.push(op(21, reg, 0, 0));
            w.push(v as u32);
        }
    }

    /// A random program. Top-level jumps go forward only; with a third of the programs each, a
    /// bounded backward loop is added: a for-loop (op 36: counter 7, limit 8, step 9 of ints
    /// and floats, counting up or down by one, to a limit of at most 3) or a countdown (a
    /// counter in 7 decremented by 1 through op 13, `7 > 0` compared into 9, op 1 jumping back
    /// while true). Loop bodies are one to three random instructions that write only registers
    /// 3 to 5 and are straight-line scalar ops (no jumps, calls, tables or pushes, which would
    /// repeat), so every loop ends.
    /// The last word is `return nil`, which is also the second function (index 1).
    fn program(r: &mut Rng) -> Vec<u32> {
        let len = 10 + r.next_u32() % 14;
        let kind = r.next_u32() % 3;
        let mut w: Vec<u32> = Vec::new();
        let mut pushes = 0;
        let mut looped = kind == 0;
        // The loop template's words: from its first constant load to just after its jump back.
        let mut region = (usize::MAX, usize::MAX);
        while (w.len() as u32) < len {
            if !looped && w.len() as u32 >= len / 2 {
                looped = true;
                let k = 1 + r.next_u32() % 3;
                let init_start = w.len();
                if kind == 1 {
                    let up = r.next_u32() % 2 == 0;
                    let lim = 1 + (r.next_u32() % 3) as i32;
                    let (a, b, s) = if up { (0, lim, 1) } else { (lim, 0, -1) };
                    for (reg, v) in [(7, a), (8, b), (9, s)] {
                        let float = r.next_u32() % 2 == 0;
                        load(&mut w, reg, float, v);
                    }
                    let start = w.len() as u32;
                    let mut none = 4;
                    for _ in 0..k {
                        emit(r, &mut w, &mut none, start + k, true);
                    }
                    w.push(op(36, 7, 8, 9));
                    w.push(start);
                } else {
                    let float = r.next_u32() % 2 == 0;
                    load(&mut w, 7, float, 1 + (r.next_u32() % 4) as i32);
                    load(&mut w, 8, float, 1);
                    load(&mut w, 10, float, 0);
                    let start = w.len() as u32;
                    let mut none = 4;
                    for _ in 0..k {
                        emit(r, &mut w, &mut none, start + k, true);
                    }
                    w.push(op(13, 7, 7, 8));
                    w.push(op(6, 9, 7, 10));
                    w.push(op(1, 9, 0, 0) | start << 16);
                }
                region = (init_start, w.len());
                continue;
            }
            let at = w.len() as u32;
            emit(r, &mut w, &mut pushes, len.max(at + 2), false);
        }
        w.push(op(42, 0, 0, 0));
        // A jump must not land on a constant word (it would decode as an instruction, possibly a
        // backward jump): move such targets on to the next real instruction.
        let mut imm_at = vec![false; w.len()];
        let mut jumps: Vec<(usize, bool)> = Vec::new();
        let mut i = 0;
        while i < w.len() {
            match w[i] & 0xff {
                0..=2 => {
                    jumps.push((i, false));
                    i += 1;
                }
                36 => {
                    jumps.push((i + 1, true));
                    imm_at[i + 1] = true;
                    i += 2;
                }
                20..=23 | 29 | 37..=39 => {
                    imm_at[i + 1] = true;
                    i += 2;
                }
                _ => i += 1,
            }
        }
        for (i, whole) in jumps {
            let mut t = if whole { w[i] } else { w[i] >> 16 } as usize;
            // Never into the middle of a loop template from before it: with its counters not
            // loaded (nil words compare equal as the same type) the loop would not end. Go
            // through its first load instead.
            if i < region.0 && t > region.0 && t < region.1 {
                t = region.0;
            }
            while t < imm_at.len() && imm_at[t] {
                t += 1;
            }
            w[i] = if whole {
                t as u32
            } else {
                (w[i] & 0xffff) | (t as u32) << 16
            };
        }
        w
    }

    /// Random programs over a register file of two tables, a function pair, scalars and nil:
    /// every opcode with its type combinations (the real table, call and release code runs
    /// underneath; the C functions of op 33 are fakes).
    #[test]
    fn vm_execute_boundary() {
        run(a_vm_execute, 0x0022_27d0, 400, &|c, r, seed| {
            // The C function table: fakes.
            for i in 0..8u32 {
                put32(c, C_FUNCTIONS + 4 * i, FAKE + 0x40 + 0x10 * i);
            }
            let ops = program(r);
            let n = ops.len() as u32;
            put32(c, CODE, 0);
            put32(c, CODE + 4, 0x10 + 4 * n);
            put32(c, CODE + 8, 0x10 + 4 * n + 0x20);
            put32(c, CODE + 12, 0);
            for (i, w) in ops.iter().enumerate() {
                put32(c, CODE + 0x10 + 4 * i as u32, *w);
            }
            // Function table: entry 0 (the program: start, registers for nested calls,
            // 4 arguments) and entry 1 (the last op).
            let ft = CODE + 0x10 + 4 * n;
            put32(c, ft + 4, 0);
            put32(c, ft + 8, 8);
            put32(c, ft + 0xc, 4);
            put32(c, ft + 0x10 + 4, n - 1);
            put32(c, ft + 0x10 + 8, 8);
            put32(c, ft + 0x10 + 0xc, 0);
            put32(c, FUNC, CODE);
            put32(c, FUNC + 4, 0);
            // The register file (count header, 7 values) and the VM object.
            put32(c, REGS, NREGS);
            let regs = REGS + 0x10;
            put32(c, VM, regs);
            // Two tables with a few entries (refcount 3: a few releases keep them).
            let t0 = make_table(c, DATA + 0x7e00, 2 + seed % 3);
            let t1 = make_table(c, DATA + 0x7e10, 4);
            for t in [DATA + 0x7e00, DATA + 0x7e10] {
                for _ in 0..(r.next_u32() % 5) {
                    let key = [r.next_u32() % 6, 0, pick_of(r, &[1, 1, 3])];
                    let ty = pick_of(r, &[1, 2, 3, 5]);
                    setup_set(c, t, key, [r.next_u32() % 100, 0, ty]);
                }
            }
            put32(c, t0 + TB_REFCOUNT, 3);
            put32(c, t1 + TB_REFCOUNT, 3);
            let set = |c: &mut Cpu, i: u32, w0: u32, w1: u32, ty: u32| {
                put32(c, regs + 12 * i, w0);
                put32(c, regs + 12 * i + 4, w1);
                put32(c, regs + 12 * i + 8, ty);
            };
            set(c, 0, t0, 0, 4);
            set(c, 1, t1, 0, 4);
            set(c, 2, CODE, 1, 5);
            for i in 3..6 {
                let ty = pick_of(r, &[0, 1, 1, 2, 3]);
                let w0 = if ty == 2 {
                    r.edge_f32()
                } else {
                    r.next_u32() % 9
                };
                set(c, i, w0, 0, ty);
            }
            for i in 6..NREGS {
                set(c, i, 0, 0, 0);
            }
            put32(c, NIL, 0);
            put32(c, NIL + 4, 0);
            put32(c, NIL + V_TYPE, 0);
            put32(c, RESULT + V_TYPE, pick_of(r, &[0, 1, 2]));
            stack(c, 0);
            args(c, &[VM, FUNC, RESULT]);
        });
    }

    // --- List n6-luno-2. --------------------------------------------------------------------

    /// Random words back from the id view.
    #[test]
    fn as_id_boundary() {
        store_v0!(t, a_pass_through);
        run(t, 0x0022_6620, 40, &|c, r, _| args(c, &[r.next_u32()]));
    }

    #[test]
    fn return_zero_boundary() {
        store_v0!(t, a_return_zero);
        run(t, 0x0022_24a0, 10, &|c, _, _| stack(c, 0));
    }

    /// The built-in constant area and the nil value filled with nonzero garbage (so every store
    /// shows), the nil value of a type (a table reference with refcount 5 for type 4).
    fn static_area(c: &mut Cpu, r: &mut Rng) {
        let mut a = 0x004c_8d00;
        while a < 0x004c_90c0 {
            put32(c, a, r.next_u32() | 1);
            a += 4;
        }
        let table = DATA + 0x400;
        table_obj(c, table, 5, 0);
        let ty = pick_of(r, &[0, 1, 2, 4]);
        put32(c, NIL, if ty == 4 { table } else { r.next_u32() });
        put32(c, NIL + V_TYPE, ty);
        stack(c, 0);
    }

    /// `(1, 0xffff)` writes the table; `(0, 0xffff)` destroys the nil value (the real
    /// `LunoVMRegister_dtor`); any other priority does nothing.
    #[test]
    fn static_init_destroy_boundary() {
        run(a_static_init_destroy, 0x0022_5de8, SEEDS, &|c, r, seed| {
            static_area(c, r);
            // First store of each GP-relative literal, in pool order.
            let stores = [
                0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 14, 15, 16, 17, 20, 21, 22, 33, 34, 35, 36, 37, 39,
                40, 46, 69, 70, 80, 82, 79, 84, 85, 102, 103, 117, 123, 112, 104, 108, 107, 111,
                114, 124, 127, 136, 137, 138, 139, 141, 149, 150, 152, 154, 157, 171, 172, 182,
                184, 186, 189, 190, 204, 205, 207, 208, 211, 212, 214, 215,
            ];
            crate::difftest::put_words(c, 0x0049_ddec, &stores.map(|i| STATIC_INIT_WORDS[i].1));
            let (init, prio) = [(1, 0xffff), (0, 0xffff), (1, 5), (0, 0xfffe)][(seed % 4) as usize];
            args(c, &[init, prio]);
        });
    }

    #[test]
    fn global_ctors_boundary() {
        run(a_global_ctors, 0x0022_67f0, 40, &|c, r, _| {
            static_area(c, r)
        });
    }

    #[test]
    fn global_dtors_boundary() {
        run(a_global_dtors, 0x0022_6810, 40, &|c, r, _| {
            static_area(c, r)
        });
    }

    /// A table of 2 to 4 buckets (modulus 1 to 3: long chains) filled through the real `Set`
    /// with keys of types 1, 2 and 3 (the words include 1.0 and 2.0, so int/float key
    /// equalities hit); a lookup of a random key of one of the types: empty bucket, first node,
    /// chain hit, chain end.
    fn filled_table(c: &mut Cpu, r: &mut Rng, seed: u32, key_types: &[u32]) -> u32 {
        let tref = DATA + 0x100;
        make_table(c, tref, 2 + seed % 3);
        let word = |r: &mut Rng| {
            pick_of(
                r,
                &[
                    0,
                    1,
                    2,
                    3,
                    4,
                    5,
                    6,
                    7,
                    0x3f80_0000,
                    0x4000_0000,
                    0x4040_0000,
                ],
            )
        };
        for _ in 0..(r.next_u32() % 8) {
            let ty = pick_of(r, key_types);
            let (k, w) = ([word(r), r.next_u32(), ty], pick_of(r, &[1, 2, 3, 5]));
            setup_set(c, tref, k, [r.next_u32(), r.next_u32(), w]);
        }
        tref
    }

    #[test]
    fn table_find_boundary() {
        store_v0!(t, a_table_find);
        run(t, 0x0022_5248, SEEDS, &|c, r, seed| {
            let tref = filled_table(c, r, seed, &[1, 1, 2, 3, 3]);
            let kp = DATA + 0x300;
            let ty = pick_of(r, &[1, 2, 3, 3]);
            let w = pick_of(
                r,
                &[
                    0,
                    1,
                    2,
                    3,
                    4,
                    5,
                    6,
                    7,
                    0x3f80_0000,
                    0x4000_0000,
                    0x4040_0000,
                ],
            );
            put32(c, kp, w);
            put32(c, kp + 4, r.next_u32());
            put32(c, kp + V_TYPE, ty);
            stack(c, 0);
            args(c, &[tref, kp]);
        });
    }

    /// Id keys (some int and float ones, which never match) in a table of 2 to 4 buckets, a
    /// lookup of a small int: the real `AsId` and destructor of the temporary each round.
    #[test]
    fn table_find_int_boundary() {
        store_v0!(t, a_table_find_int);
        run(t, 0x0022_50e0, SEEDS, &|c, r, seed| {
            let tref = filled_table(c, r, seed, &[3, 3, 3, 1, 2]);
            stack(c, 0);
            args(c, &[tref, r.next_u32() % 8]);
        });
    }

    /// A table whose node block has none to three nodes (or no block at all) and a modulus of
    /// 0, 1, 3, 5 or -1 (no new nodes).
    #[test]
    fn table_clear_boundary() {
        run(a_table_clear, 0x0022_4f68, SEEDS, &|c, _, seed| {
            let tref = DATA + 0x100;
            let table = DATA + 0x400;
            put32(c, tref, table);
            let nodes = if seed % 5 == 0 {
                0
            } else {
                node_block(c, DATA + 0x600, seed % 4)
            };
            table_obj(c, table, 1, nodes);
            put32(
                c,
                table + TB_MODULUS,
                [0, 1, 3, 5, 0xffff_ffff][(seed / 5 % 5) as usize],
            );
            stack(c, 0);
            args(c, &[tref]);
        });
    }

    /// Gate of the `LunoVMRegister_Read` fake of `table_read_boundary`.
    const GATE_REG_READ: u32 = DATA + 0x500c;

    /// `LunoVMRegister_Read`, answered 0 (the value is left cleared) while `GATE_REG_READ` is on.
    fn fake_reg_read(c: &mut Cpu) {
        if c.bus.read32(GATE_REG_READ) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// The stream's reads are fakes, so the entry count is the stack fill (0 to 7 entries; the
    /// real `LunoVMRegister_Read` reads types 0 to 7 from the same fill, `cLunoTable_Read` of a
    /// nested table is the logging fake) over a table with a few old nodes (or none) and a
    /// modulus of 1, 3, 7 or -1.
    #[test]
    fn table_read_boundary() {
        run(a_table_read, 0x0022_59a8, SEEDS, &|c, r, seed| {
            let tref = DATA + 0x100;
            let table = DATA + 0x1000;
            put32(c, tref, table);
            let nodes = if seed % 4 == 0 {
                0
            } else {
                node_block(c, DATA + 0x1200, seed % 4)
            };
            table_obj(c, table, 1, nodes);
            let modulus = [1, 3, 7, 0xffff_ffff][(seed / 4 % 4) as usize];
            put32(c, table + TB_MODULUS, modulus);
            let s = stream(c, r, DATA + 0x2000);
            put32(c, GATE_READ, MAGIC);
            args(c, &[tref, s, r.next_u32()]);
            let fill = if modulus == 0xffff_ffff {
                0
            } else {
                [0, 1, 2, 3, 4, 5, 7][(seed / 16 % 7) as usize]
            };
            // The real `LunoVMRegister_Read` of a second entry reads stale words of the
            // earlier callees' frames (return addresses, which differ between the two
            // sides): up to one entry runs the real reader, more entries a fake one.
            hook(0x0022_5ca0, fake_reg_read);
            put32(c, GATE_REG_READ, if fill > 1 { MAGIC } else { 0 });
            stack(c, fill);
        });
    }

    /// Every type pair (weighted to equal ones), float words from the edge cases, `out` now
    /// and then the same value as `a`.
    #[test]
    fn register_add_boundary() {
        store_v0!(t, a_register_add);
        run(t, 0x0022_6628, 400, &|c, r, seed| {
            let (out, a, b) = (DATA + 0x100, DATA + 0x200, DATA + 0x300);
            for at in [out, a, b] {
                let ty = pick_of(r, &[0, 1, 1, 2, 2, 3, 3, 4, 5]);
                let w = match ty {
                    2 => r.edge_f32(),
                    1 | 3 => {
                        let (x, y) = (r.next_u32(), r.next_u32() % 9);
                        pick_of(r, &[x, y, 0x3f80_0000, 0xffff_ffff])
                    }
                    _ => r.next_u32(),
                };
                put32(c, at, w);
                put32(c, at + 4, r.next_u32());
                put32(c, at + V_TYPE, ty);
            }
            put32(c, NIL, r.next_u32());
            put32(c, NIL + 4, r.next_u32());
            put32(c, NIL + V_TYPE, pick_of(r, &[0, 1, 2]));
            stack(c, 0);
            args(c, &[if seed % 5 == 0 { a } else { out }, a, b]);
        });
    }

    /// As `vm_call_boundary` with the value as an argument: a table reference, a function
    /// pair, a float or an int; 0 to 3 registers.
    #[test]
    fn vm_call_with_arg_boundary() {
        run(a_vm_call_with_arg, 0x0022_2648, SEEDS, &|c, r, seed| {
            let state = DATA + 0x1000;
            let script = DATA + 0x1100;
            let out = DATA + 0x1200;
            let table = DATA + 0x1800;
            let table2 = DATA + 0x1900;
            let gc_table = DATA + 0x1a00;
            for t in [table, table2, gc_table] {
                table_obj(c, t, 100, 0);
            }
            if seed % 2 == 0 {
                fill_heap(c, gc_table);
            }
            put32(c, state, script);
            put32(c, state + 4, 0);
            put32(c, script + 4, 0x10);
            put32(c, script + 0x14, 0);
            put32(c, script + 0x18, seed % 4);
            put32(c, script + 0x1c, 0);
            let arg = DATA + 0x1300;
            put32(c, arg, table);
            let value = DATA + 0x1400;
            let (word0, ty) = match seed / 4 % 4 {
                0 => (table2, 4),
                1 => (r.next_u32(), 5),
                2 => (r.next_u32(), 2),
                _ => (r.next_u32(), 1),
            };
            put32(c, value, word0);
            put32(c, value + 4, r.next_u32());
            put32(c, value + V_TYPE, ty);
            args(c, &[out, state, arg, value, DATA + 0x1500]);
        });
    }

    /// A script that jumps to itself: 64 cycles a jump, `pc` put back after an event, the halt
    /// after two seconds of them.
    #[test]
    fn vm_execute_lets_time_pass_on_a_backward_jump() {
        use crate::waits::testing::{NEVER, watch};
        const JUMP_TO_0: u32 = 0;
        const NO_OP: u32 = 0xff;
        let mut c = crate::difftest::fresh();
        c.pc = 0x1234;
        // One instruction, and a function that starts at it and takes no arguments.
        put32(&mut c, CODE + 4, 0x14);
        put32(&mut c, CODE + 0x10, JUMP_TO_0);
        for i in 0..4 {
            put32(&mut c, CODE + 0x14 + 4 * i, 0);
        }
        put32(&mut c, FUNC, CODE);
        put32(&mut c, FUNC + 4, 0);
        let end = |c: &mut Cpu, n: usize| {
            if n == 2 {
                put32(c, CODE + 0x10, NO_OP)
            }
        };
        let run = |c: &mut Cpu| assert!(vm_execute(c, VM, FUNC, RESULT).is_ok());
        let w = watch(&mut c, 100, end, run);
        assert_eq!(w.events, [(128, 0x1234), (256, 0x1234)]);
        assert_eq!((w.halts.len(), w.end), (0, (256, 0x1234)));
        put32(&mut c, CODE + 0x10, JUMP_TO_0);
        let w = watch(&mut c, NEVER, end, run);
        assert_eq!(w.halts.len(), 1);
        assert_eq!((w.halts[0].0, w.halts[0].1), (589_824_064, EXECUTE));
    }
}

#[cfg(test)]
mod table_view_tests {
    use super::*;

    /// The view round-trips the whole 0x14-byte block, the two raw words included.
    #[test]
    fn table_view_round_trips() {
        let mut c = Cpu::detached();
        let at = 0x10_0000;
        for i in 0..TABLE_SIZE / 4 {
            c.bus.write32(at + 4 * i, 0x1111_1111 * (i + 1));
        }
        let loaded = LunoTable::load(&mut c.bus, at);
        assert_eq!(
            loaded,
            LunoTable {
                base: [0x1111_1111, 0x2222_2222],
                refcount: 0x3333_3333,
                modulus: 0x4444_4444,
                nodes: 0x5555_5555,
            }
        );
        for i in 0..TABLE_SIZE / 4 {
            c.bus.write32(at + 4 * i, 0);
        }
        loaded.store(&mut c.bus, at);
        for i in 0..TABLE_SIZE / 4 {
            assert_eq!(c.bus.read32(at + 4 * i), 0x1111_1111 * (i + 1));
        }
    }

    /// The bucket is `word % modulus` (a zero modulus leaves the word), 0x20 bytes per node; the
    /// last reference release reports zero.
    #[test]
    fn table_methods() {
        let mut t = LunoTable {
            modulus: 7,
            nodes: 0x1000,
            refcount: 2,
            ..LunoTable::default()
        };
        assert_eq!(t.bucket_node(10), 0x1000 + 3 * 0x20);
        t.modulus = 0;
        assert_eq!(t.bucket_node(2), 0x1000 + 2 * 0x20);
        assert!(!t.release_ref());
        assert!(t.release_ref());
        t.add_ref();
        assert_eq!(t.refcount, 1);
    }
}
