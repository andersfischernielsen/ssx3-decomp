//! `src/animation/mdfarchive.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-animation-mdfarchive-1`): the animation map (`cGameAnimMap`: the name index, the
//! hash lookup, the handle table and its bank registration) and `MdfFile_CreateModel`.
//!
//! State stays in guest RAM where the register-level code still reads it, through named
//! offsets:
//!
//! - `GameAnimMap`: the 0x206 name hashes at `+0`, the order of the hashes (indices sorted by
//!   hash) at `+0x818` and the handle table (one word per animation, -1 when unset) at `+0x1030`.
//!   The map is published in a global (`gp + 0xd8c`); the sort comparator reads the hash table
//!   through another one (`gp + 0xd88`), which is set only while `qsort` runs.
//! - `MdfFile`: the model records (0x60 bytes each) at `+8` and the second section (the packed
//!   extra data of a model) at `+0xc`.
//! - A bank (`AnimBank`): a header pointer at `+4` (the entry count is the halfword at `+2` of
//!   it) and the entries (0x14 bytes each, the name hash first) at `+8`.
//!
//! Calls into code that is still register-level are `gcall`s by address (also the functions of
//! this file that call each other, so the call logs match the old bodies'). An argument
//! register that the old body leaves set for a callee is passed on (the entry `a2`/`a3` to the
//! lookup of `SetHandle`, `flags & 1` to `delete`).
//!
//! No float arithmetic here.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! saved registers (apart from the 0x80-byte frame whose first bytes hold the model name
//! `MdfFile_CreateModel` hands to the allocator), the scratch values the old bodies left in
//! registers (`RegisterBank` also carried garbage upper bits of `s0` through its loop; only the
//! low byte is ever used; the argument registers a callee left behind, which the next call of
//! the old body saw, are zero in the typed calls).

use crate::abi::{arg, ret, set_ret};
use crate::call::{gcall, Unwound};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `FindHash(map, hash)`.
const FIND_HASH: u32 = 0x0031_4e88;
/// `SetHandle(map, hash, value)`.
const SET_HANDLE: u32 = 0x0031_4ef0;
/// `GameAnimMap_CompareNameIndex`, the comparator `qsort` is given.
const COMPARE_NAME_INDEX: u32 = 0x0031_4d60;
/// `StrHash(string)`.
const STR_HASH: u32 = 0x0031_7670;
/// `operator new(size, tag, flags, align)`.
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
/// `operator delete` (`__builtin_delete`).
const DELETE: u32 = 0x0031_7e50;
/// `EAC_Unpack(source, dest)`.
const EAC_UNPACK: u32 = 0x003b_47f8;
/// `EA_MemCopy(dest, source, size)`.
const EA_MEM_COPY: u32 = 0x003e_6574;
/// `sprintf(buf, format, ...)`.
const SPRINTF: u32 = 0x0041_7828;
/// `memset(ptr, value, size)`.
const MEMSET: u32 = 0x0041_6210;
/// `qsort(base, count, size, compare)`.
const QSORT: u32 = 0x0041_8ef8;

// --- Guest data. -------------------------------------------------------------------------------

/// The number of animations (names, hashes, handles).
const ANIM_COUNT: u32 = 0x206;
/// The table of the animation names (`char*[0x206]`, `0x490000 - 0x3040`).
const NAME_TABLE: u32 = 0x0048_cfc0;
/// The published map (`gp + 0xd8c`).
const GAME_ANIM_MAP: u32 = 0x004a_3e7c;
/// The hash table the comparator reads (`gp + 0xd88`).
const SORT_HASHES: u32 = 0x004a_3e78;
/// The handle `UnregisterBank` stores (`D_004A5950`, `gp + 0x2860`).
const UNSET_HANDLE: u32 = 0x004a_5950;

// `GameAnimMap`.
const MAP_HASHES: u32 = 0x0;
const MAP_ORDER: u32 = 0x818;
const MAP_HANDLES: u32 = 0x1030;
/// The size of the handle table.
const MAP_HANDLES_SIZE: u32 = 0x818;

// A bank (`AnimBank`).
const BANK_HEADER: u32 = 0x4;
const BANK_ENTRIES: u32 = 0x8;
/// The entry count in the bank's header (a halfword).
const HEADER_COUNT: u32 = 0x2;
const ENTRY_SIZE: u32 = 0x14;

// `MdfFile` and its model records.
const MDF_MODELS: u32 = 0x8;
const MDF_SECOND: u32 = 0xc;
const MODEL_SIZE: u32 = 0x60;
/// The offset of the packed extra data in the second section.
const MODEL_EXTRA_OFFSET: u32 = 0x10;
/// The size of the extra data (0: none).
const MODEL_EXTRA_SIZE: u32 = 0x14;
/// The format `sprintf` names the model with (`0x490000 - 0x5a30`).
const MODEL_NAME_FORMAT: u32 = 0x0048_a5d0;
/// The flags of the model allocation.
const MODEL_ALLOC_FLAGS: u32 = 0x0300_0000;
/// The size of the frame that holds the model's name.
const NAME_FRAME: u32 = 0x80;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The halfword at `a`, sign-extended.
fn rd16s(c: &mut Cpu, a: u32) -> i32 {
    c.lh(a) as i32
}

/// Run `f` with a scratch frame of `size` bytes below `sp`; `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// The entry count of a bank.
fn bank_count(c: &mut Cpu, bank: u32) -> i32 {
    let header = rd32(c, bank + BANK_HEADER);
    rd16s(c, header + HEADER_COUNT)
}

// --- The animation map. ------------------------------------------------------------------------

/// `GameAnimMap* GameAnimMap_ctor(GameAnimMap* this)` (0x314d98): publish the map.
pub fn game_anim_map_ctor(c: &mut Cpu, this: u32) -> u32 {
    wr32(c, GAME_ANIM_MAP, this);
    this
}

/// `GameAnimMap::~GameAnimMap(int flags)` (0x314db0): unpublish the map and free `this` when
/// flag bit 0 is set.
pub fn game_anim_map_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, GAME_ANIM_MAP, 0);
    if flags & 1 != 0 {
        gcall(c, DELETE, [this, flags & 1])?;
    }
    Ok(())
}

/// `int GameAnimMap_CompareNameIndex(int* a, int* b)` (0x314d60): the `qsort` comparator over
/// the hash table at `gp + 0xd88`, ordering the indices by hash; -1 when `*a` has the smaller
/// hash, else 1 (also for equal hashes).
pub fn game_anim_map_compare_name_index(c: &mut Cpu, a: u32, b: u32) -> i32 {
    let ia = rd32(c, a);
    let ib = rd32(c, b);
    let hashes = rd32(c, SORT_HASHES);
    let ha = rd32(c, ia.wrapping_shl(2).wrapping_add(hashes));
    let hb = rd32(c, ib.wrapping_shl(2).wrapping_add(hashes));
    if ha < hb {
        -1
    } else {
        1
    }
}

/// `void GameAnimMap_BuildNameIndex(GameAnimMap* this)` (0x314dd8): hash the 0x206 fixed
/// animation names into the map, fill the order with their indices, sort the order by hash
/// (the comparator reads the hashes through `gp + 0xd88` meanwhile) and clear the handles.
pub fn game_anim_map_build_name_index(c: &mut Cpu, this: u32) -> R<()> {
    for i in 0..ANIM_COUNT {
        let name = rd32(c, NAME_TABLE + 4 * i);
        let hash = gcall(c, STR_HASH, [name])?;
        wr32(c, this + MAP_ORDER + 4 * i, i);
        wr32(c, this + MAP_HASHES + 4 * i, hash);
    }
    wr32(c, SORT_HASHES, this);
    gcall(
        c,
        QSORT,
        [this + MAP_ORDER, ANIM_COUNT, 4, COMPARE_NAME_INDEX],
    )?;
    wr32(c, SORT_HASHES, 0);
    gcall(
        c,
        MEMSET,
        [this + MAP_HANDLES, 0xffff_ffff, MAP_HANDLES_SIZE],
    )?;
    Ok(())
}

/// `int GameAnimMap_FindHash(GameAnimMap* this, u32 hash)` (0x314e88): binary search of the
/// order (indices sorted by hash) for `hash`; the animation's index, or -1.
pub fn game_anim_map_find_hash(c: &mut Cpu, this: u32, hash: u32) -> i32 {
    let mut lo: i32 = 0;
    let mut hi: i32 = ANIM_COUNT as i32;
    loop {
        let mid = (lo + hi) / 2;
        let index = rd32(c, this + MAP_ORDER + 4 * mid as u32);
        let found = rd32(c, this.wrapping_add(index.wrapping_shl(2)));
        if hash == found {
            return index as i32;
        }
        if hash < found {
            hi = mid;
        } else {
            lo = mid + 1;
        }
        if lo >= hi {
            return -1;
        }
    }
}

/// `void GameAnimMap_SetHandle(GameAnimMap* this, u32 hash, void* value)` (0x314ef0): store
/// `value` in the handle of the animation named `hash`, when there is one. `a3` is the entry
/// `a3` (the lookup is called with the registers as they stand).
pub fn game_anim_map_set_handle(c: &mut Cpu, this: u32, hash: u32, value: u32, a3: u32) -> R<()> {
    let index = gcall(c, FIND_HASH, [this, hash, value, a3])? as i32;
    if index >= 0 {
        let handle = this
            .wrapping_add((index as u32).wrapping_shl(2))
            .wrapping_add(MAP_HANDLES);
        wr32(c, handle, value);
    }
    Ok(())
}

/// `void GameAnimMap_RegisterBank(GameAnimMap* this, int kind, AnimBank* bank)` (0x314f30): for
/// each entry `i` of the bank (the count is re-read every round), set the handle of the entry's
/// hash to `(kind & 0xff) | i << 8`.
pub fn game_anim_map_register_bank(c: &mut Cpu, this: u32, kind: u32, bank: u32) -> R<()> {
    let kind = kind & 0xff;
    let mut i: i32 = 0;
    if bank_count(c, bank) > 0 {
        loop {
            let entries = rd32(c, bank + BANK_ENTRIES);
            let hash = rd32(c, entries.wrapping_add((i as u32).wrapping_mul(ENTRY_SIZE)));
            let handle = kind | ((i as u32) << 8);
            i += 1;
            gcall(c, SET_HANDLE, [this, hash, handle])?;
            if i >= bank_count(c, bank) {
                break;
            }
        }
    }
    Ok(())
}

/// `void GameAnimMap_UnregisterBank(GameAnimMap* this, AnimBank* bank)` (0x314fe8): reset the
/// handle of every entry of the bank (the count is re-read every round) to `D_004A5950`.
pub fn game_anim_map_unregister_bank(c: &mut Cpu, this: u32, bank: u32) -> R<()> {
    let mut i: i32 = 0;
    if bank_count(c, bank) > 0 {
        loop {
            let entries = rd32(c, bank + BANK_ENTRIES);
            let hash = rd32(c, entries.wrapping_add((i as u32).wrapping_mul(ENTRY_SIZE)));
            let unset = rd32(c, UNSET_HANDLE);
            i += 1;
            gcall(c, SET_HANDLE, [this, hash, unset])?;
            if i >= bank_count(c, bank) {
                break;
            }
        }
    }
    Ok(())
}

// --- The model archive. -------------------------------------------------------------------------

/// `void* MdfFile_CreateModel(MdfFile* this, int index)` (0x314cb0): name a new model after the
/// record (`sprintf` into a frame buffer), allocate the record plus its extra data under that
/// name, copy the 0x60-byte record and unpack the extra data behind it (when there is any).
/// Returns the new model.
pub fn mdf_file_create_model(c: &mut Cpu, this: u32, index: i32) -> R<u32> {
    let offset = (index as u32).wrapping_mul(MODEL_SIZE);
    framed(c, NAME_FRAME, |c, name| {
        let record = rd32(c, this + MDF_MODELS).wrapping_add(offset);
        gcall(c, SPRINTF, [name, MODEL_NAME_FORMAT, record])?;
        let record = rd32(c, this + MDF_MODELS).wrapping_add(offset);
        let size = rd32(c, record + MODEL_EXTRA_SIZE).wrapping_add(MODEL_SIZE);
        let model = gcall(c, OPERATOR_NEW_NAMED, [size, name, MODEL_ALLOC_FLAGS, 0])?;
        let record = rd32(c, this + MDF_MODELS).wrapping_add(offset);
        gcall(c, EA_MEM_COPY, [model, record, MODEL_SIZE])?;
        let record = rd32(c, this + MDF_MODELS).wrapping_add(offset);
        if rd32(c, record + MODEL_EXTRA_SIZE) != 0 {
            let packed =
                rd32(c, this + MDF_SECOND).wrapping_add(rd32(c, record + MODEL_EXTRA_OFFSET));
            gcall(c, EAC_UNPACK, [packed, model.wrapping_add(MODEL_SIZE)])?;
        }
        Ok(model)
    })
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

fn a_create_model(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mdf_file_create_model(c, arg(c, 0), arg(c, 1) as i32);
    done(c, ra, r);
}

fn a_compare_name_index(c: &mut Cpu) {
    let r = game_anim_map_compare_name_index(c, arg(c, 0), arg(c, 1));
    set_ret(c, r as u32);
    ret(c);
}

fn a_ctor(c: &mut Cpu) {
    let r = game_anim_map_ctor(c, arg(c, 0));
    set_ret(c, r);
    ret(c);
}

fn a_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_anim_map_dtor(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_build_name_index(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_anim_map_build_name_index(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_find_hash(c: &mut Cpu) {
    let r = game_anim_map_find_hash(c, arg(c, 0), arg(c, 1));
    set_ret(c, r as u32);
    ret(c);
}

fn a_set_handle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_anim_map_set_handle(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_void(c, ra, r);
}

fn a_register_bank(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_anim_map_register_bank(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_unregister_bank(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_anim_map_unregister_bank(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_4cb0, a_create_model, "MdfFile_CreateModel"),
    (
        0x0031_4d60,
        a_compare_name_index,
        "GameAnimMap_CompareNameIndex",
    ),
    (0x0031_4d98, a_ctor, "GameAnimMap_ctor"),
    (0x0031_4db0, a_dtor, "GameAnimMap_dtor"),
    (
        0x0031_4dd8,
        a_build_name_index,
        "GameAnimMap_BuildNameIndex",
    ),
    (0x0031_4e88, a_find_hash, "GameAnimMap_FindHash"),
    (0x0031_4ef0, a_set_handle, "GameAnimMap_SetHandle"),
    (0x0031_4f30, a_register_bank, "GameAnimMap_RegisterBank"),
    (0x0031_4fe8, a_unregister_bank, "GameAnimMap_UnregisterBank"),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA, GAME_GP};

    const SEEDS: u32 = 120;
    /// The gate of the fake callees (the real bodies run when it is off), where the `qsort` fake
    /// notes the comparator table it saw, and where the wrappers store `v0`.
    const GATE: u32 = DATA + 0x5800;
    const MAGIC: u32 = 0x5d00_0006;
    const QS_SEEN: u32 = DATA + 0x5804;
    const RES: u32 = DATA + 0x5808;
    /// The memory the faked allocator hands out.
    const NEWMEM: u32 = DATA + 0x4000;
    /// The map, a bank with its header and entries, the file, its models and second section.
    const MAP: u32 = DATA + 0x10000;
    const BANK: u32 = DATA + 0x200;
    const BHDR: u32 = DATA + 0x300;
    const ENTRIES: u32 = DATA + 0x400;
    const FILE: u32 = DATA + 0x100;
    const MODELS: u32 = DATA + 0x1000;
    const SECOND: u32 = DATA + 0x2000;
    /// The names (8 bytes each) of the name-index fixture.
    const NAMES: u32 = DATA + 0x20000;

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
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d06_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------
    //
    // They only set `v0`, and leave `a1..a3` zero on return (a real callee leaves them dead; the
    // old bodies' next call would see that residue, the typed calls pass zero).

    fn finish(c: &mut Cpu, v0: u32) {
        c.g[V0][0] = sx(v0);
        for r in [A1, A2, A3] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fk_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fk_new), ssx3_ee::s10::f_00317e30__generated);
        }
        finish(c, NEWMEM);
    }

    fn fk_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fk_delete), ssx3_ee::s10::f_00317e50__generated);
        }
        finish(c, 0);
    }

    /// `StrHash`: FNV-1a over the string's bytes (at most 32).
    fn fk_str_hash(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fk_str_hash),
                ssx3_ee::s10::f_00317670__generated,
            );
        }
        let s = c.g[A0][0] as u32;
        let mut h: u32 = 0x811c_9dc5;
        for k in 0..32 {
            let b = c.bus.read8(s + k);
            if b == 0 {
                break;
            }
            h = (h ^ b as u32).wrapping_mul(0x0100_0193);
        }
        finish(c, h);
    }

    fn fk_unpack(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fk_unpack), ssx3_ee::s13::f_003b47f8__generated);
        }
        finish(c, 0);
    }

    /// `EA_MemCopy`: copies `a2` bytes (at most 0x100).
    fn fk_mem_copy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fk_mem_copy),
                ssx3_ee::s14::f_003e6574__generated,
            );
        }
        let (d, s, n) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
        for k in 0..n.min(0x100) {
            let b = c.bus.read8(s.wrapping_add(k));
            c.bus.write8(d.wrapping_add(k), b);
        }
        finish(c, d);
    }

    fn fk_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fk_sprintf),
                ssx3_ee::s15::f_00417828__generated,
            );
        }
        finish(c, 0);
    }

    /// `qsort`: notes the hash table the comparator would read.
    fn fk_qsort(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fk_qsort), ssx3_ee::s15::f_00418ef8__generated);
        }
        let v = c.bus.read32(GAME_GP + 0xd88);
        c.bus.write32(QS_SEEN, v);
        finish(c, 0);
    }

    /// `memset`: fills `a2` bytes (at most 0x1000) with the low byte of `a1`.
    fn fk_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fk_memset), ssx3_ee::s15::f_00416210__generated);
        }
        let (d, v, n) = (c.g[A0][0] as u32, c.g[A1][0] as u8, c.g[A2][0] as u32);
        for k in 0..n.min(0x1000) {
            c.bus.write8(d.wrapping_add(k), v);
        }
        finish(c, d);
    }

    /// `SetHandle`, for the two bank walkers (its own test leaves the gate off).
    fn fk_set_handle(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fk_set_handle),
                ssx3_ee::s10::f_00314ef0__generated,
            );
        }
        finish(c, 0);
    }

    /// Hook the fakes into the override slots (once per process) and gate them on for this
    /// machine.
    fn arm(c: &mut Cpu) {
        let slots: [(*mut fn(&mut Cpu), fn(&mut Cpu)); 9] = [
            (
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fk_new,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fk_delete,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317670),
                fk_str_hash,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B47F8),
                fk_unpack,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
                fk_mem_copy,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
                fk_sprintf,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00418EF8),
                fk_qsort,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fk_memset,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00314EF0),
                fk_set_handle,
            ),
        ];
        for (slot, f) in slots {
            hook(slot, f, prev_cell(f));
        }
        c.bus.write32(GATE, MAGIC);
    }

    // --- Fixtures. -------------------------------------------------------------------------------

    /// The hash of position `m` of a [`sorted_map`].
    fn nth(start: u32, m: u32) -> u32 {
        start + m * 0x0030_0000
    }

    /// A map whose 0x206 hashes ascend along the order: the `m`th hash (from `start`, 0x300000
    /// apart) belongs to index `(5 m + k) mod 0x206` (a permutation, as 5 and 0x206 are coprime).
    fn sorted_map(c: &mut Cpu, k: u32, start: u32) {
        for m in 0..ANIM_COUNT {
            let index = (5 * m + k) % ANIM_COUNT;
            put32(c, MAP + MAP_ORDER + 4 * m, index);
            put32(c, MAP + MAP_HASHES + 4 * index, nth(start, m));
        }
    }

    /// A query: a hit (first, last, any), a miss between two hashes, below and above all.
    fn query(r: &mut Rng, start: u32) -> u32 {
        let m = r.next_u32() % ANIM_COUNT;
        match r.next_u32() % 7 {
            0 => nth(start, 0),
            1 => nth(start, ANIM_COUNT - 1),
            2 | 3 => nth(start, m),
            4 => nth(start, m) + 1,
            5 => start.wrapping_sub(1),
            _ => nth(start, ANIM_COUNT - 1) + 1,
        }
    }

    /// Starts that put the hashes below, across and above 0x80000000.
    const STARTS: [u32; 4] = [0, 0x3000_0000, 0x7000_0000, 0x9e00_0000];

    /// Hash ties (the comparator answers 1), smaller, larger, hashes with the top bit set (an
    /// unsigned compare), the same index on both sides.
    #[test]
    fn compare_name_index_boundary() {
        store_v0!(o, ssx3_ee::s10::f_00314d60__generated);
        store_v0!(t, a_compare_name_index);
        run(o, t, 0x0031_4d60, SEEDS, &|c, r, _| {
            let table = DATA + 0x2000;
            put32(c, SORT_HASHES, table);
            for i in 0..8 {
                let v = pick(r, &[0, 5, 5, 0x8000_0000, 0xffff_ffff, 7, 0x7fff_ffff]);
                put32(c, table + 4 * i, v);
            }
            put32(c, DATA + 0x100, r.next_u32() % 8);
            put32(c, DATA + 0x104, r.next_u32() % 8);
            args(c, &[DATA + 0x100, DATA + 0x104]);
        });
    }

    /// Any previous map; `this` comes back.
    #[test]
    fn ctor_boundary() {
        store_v0!(o, ssx3_ee::s10::f_00314d98__generated);
        store_v0!(t, a_ctor);
        run(o, t, 0x0031_4d98, SEEDS, &|c, r, _| {
            put32(c, GAME_ANIM_MAP, r.next_u32());
            args(c, &[MAP]);
        });
    }

    /// Flag bit 0 clear (no delete) and set (delete with `this` and 1), other bits set or not.
    #[test]
    fn dtor_boundary() {
        run(
            ssx3_ee::s10::f_00314db0__generated,
            a_dtor,
            0x0031_4db0,
            SEEDS,
            &|c, r, _| {
                arm(c);
                put32(c, GAME_ANIM_MAP, r.next_u32());
                let flags = pick(r, &[0, 1, 2, 3, 0x1234_5678, 0xffff_ffff]);
                args(c, &[MAP, flags]);
            },
        );
    }

    /// The 0x206 names (distinct short strings, a few equal): every `StrHash` call, the order and
    /// hash words, the comparator table set while `qsort` ran and cleared after, the handle
    /// table cleared (the map starts with random words).
    #[test]
    fn build_name_index_boundary() {
        run(
            ssx3_ee::s10::f_00314dd8__generated,
            a_build_name_index,
            0x0031_4dd8,
            40,
            &|c, r, _| {
                arm(c);
                for i in 0..ANIM_COUNT {
                    let s = NAMES + 8 * i;
                    put32(c, NAME_TABLE + 4 * i, s);
                    let v = if i % 50 == 0 {
                        0x0061_6161
                    } else {
                        0x0061_6161 + (i << 8)
                    };
                    put32(c, s, v | 0x0100_0000);
                    put32(c, s + 4, 0);
                }
                for k in 0..0x612u32 {
                    put32(c, MAP + 4 * k, r.next_u32());
                }
                put32(c, SORT_HASHES, r.next_u32());
                put32(c, QS_SEEN, 0);
                args(c, &[MAP]);
            },
        );
    }

    /// Hits at the first, last and other positions of the order (a permuted order), misses
    /// between, below and above, hashes straddling 0x80000000.
    #[test]
    fn find_hash_boundary() {
        store_v0!(o, ssx3_ee::s10::f_00314e88__generated);
        store_v0!(t, a_find_hash);
        run(o, t, 0x0031_4e88, 250, &|c, r, _| {
            let start = pick(r, &STARTS);
            let k = r.next_u32() % ANIM_COUNT;
            sorted_map(c, k, start);
            let q = query(r, start);
            args(c, &[MAP, q]);
        });
    }

    /// A hit (the handle is stored at the found index) and a miss (nothing is stored); the real
    /// lookup runs, so the call log has its arguments (`a2` is the value).
    #[test]
    fn set_handle_boundary() {
        run(
            ssx3_ee::s10::f_00314ef0__generated,
            a_set_handle,
            0x0031_4ef0,
            250,
            &|c, r, _| {
                let start = pick(r, &STARTS);
                let k = r.next_u32() % ANIM_COUNT;
                sorted_map(c, k, start);
                for h in 0..ANIM_COUNT {
                    put32(c, MAP + MAP_HANDLES + 4 * h, 0xffff_ffff);
                }
                let q = query(r, start);
                let value = r.next_u32() | 0x1000;
                args(c, &[MAP, q, value]);
            },
        );
    }

    /// A bank of 0 to 5 entries (or a negative halfword count) at `ENTRIES`, random hashes.
    fn bank(c: &mut Cpu, r: &mut Rng) {
        let count = pick(r, &[0, 1, 2, 3, 5, 0xffff, 0x8000]);
        put32(c, BANK + BANK_HEADER, BHDR);
        c.bus.write16(BHDR + HEADER_COUNT, count as u16);
        put32(c, BANK + BANK_ENTRIES, ENTRIES);
        for i in 0..6 {
            put32(c, ENTRIES + ENTRY_SIZE * i, r.next_u32());
        }
    }

    /// Empty, negative (halfword 0xffff, 0x8000) and several entries; kinds with and without
    /// bits above the low byte; one `SetHandle` call per entry with `kind | i << 8`.
    #[test]
    fn register_bank_boundary() {
        run(
            ssx3_ee::s10::f_00314f30__generated,
            a_register_bank,
            0x0031_4f30,
            SEEDS,
            &|c, r, _| {
                arm(c);
                bank(c, r);
                let wide = r.next_u32();
                let kind = pick(r, &[0, 1, 3, 0xff, 0x1ab, wide]);
                args(c, &[MAP, kind, BANK]);
            },
        );
    }

    /// As `register_bank`; every call stores the word at `D_004A5950`.
    #[test]
    fn unregister_bank_boundary() {
        run(
            ssx3_ee::s10::f_00314fe8__generated,
            a_unregister_bank,
            0x0031_4fe8,
            SEEDS,
            &|c, r, _| {
                arm(c);
                bank(c, r);
                put32(c, UNSET_HANDLE, r.next_u32());
                args(c, &[MAP, BANK]);
            },
        );
    }

    /// Records with and without extra data (the unpack is made or not), the indices -1 to 3, a
    /// random record copied to the faked allocator's block.
    #[test]
    fn create_model_boundary() {
        store_v0!(o, ssx3_ee::s10::f_00314cb0__generated);
        store_v0!(t, a_create_model);
        run(o, t, 0x0031_4cb0, SEEDS, &|c, r, _| {
            arm(c);
            put32(c, FILE + MDF_MODELS, MODELS);
            put32(c, FILE + MDF_SECOND, SECOND);
            for i in 0..5u32 {
                let rec = MODELS + MODEL_SIZE * i - MODEL_SIZE;
                for w in 0..24 {
                    put32(c, rec + 4 * w, r.next_u32());
                }
                put32(c, rec + MODEL_EXTRA_SIZE, pick(r, &[0, 0x40, 0x1000]));
                put32(c, rec + MODEL_EXTRA_OFFSET, r.next_u32() & 0xfff);
            }
            let index = pick(r, &[0xffff_ffff, 0, 1, 2, 3]);
            args(c, &[FILE, index]);
        });
    }
}
