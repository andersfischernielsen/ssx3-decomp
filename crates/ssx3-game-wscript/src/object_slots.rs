//! Object-slot and section-script lookup, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-script-slots`): `tWScriptCache_GetObjectSlot` (a script function's slot of an
//! object) and `World_GetSectionScriptFunc` (the script function a handle names in the world's
//! section caches).
//!
//! The script cache header and its entries are typed state
//! (`ssx3_game_base::wscript_state::{WScriptCache, WScriptCacheEntry}`, issue #407): the slot
//! lookup reads the entry's script data with one `read_cache_entry`. The objects' scripts, the
//! script images and their slot rows stay in guest RAM, through named offsets. The reads happen
//! in the old bodies' order (the handle cell is read before the world, and nothing is read after
//! the call).
//!
//! Widths: every argument of both functions is consumed as a 32-bit word. Read from the twins:
//! `a0` and `a1` of the slot lookup only as the base of a `lw` address, `a2` only as
//! `(a2 as u32) << 2` (bits 30 and 31 of the class drop out; the row sum wraps at 32 bits), `a3`
//! and `t0` not at all (`tools/argreads.py`: `no`). The slot answer is a `lw` result or all ones,
//! so it is a sign-extended word as a whole register (`set_ret` is exact). The section lookup
//! takes the handle by pointer (`a1`: the cell holds the section in its low byte, the entry in
//! the other 24 bits, shifted logically, so a negative cell is no different) and answers the
//! whole 64-bit `v0` its callee left (`gcall`'s word would truncate it).
//!
//! The section lookup calls `tWScriptCache_GetTableEntry(cache, index)` (0x3adc50) by address.
//! That callee reads `a0` as an address (`lh`, then `lw` at `+8`) and `a1` only as
//! `(a1 as u32) << 2`; the old body's `a2` (the world's script table) and `a3` (the caller's)
//! are not read (generated twin, its hand-written port, peak3's `func_003ADC50(entry*, int)`,
//! `argreads.py`: `no`), so `gcall`'s zeros are exact.
//!
//! Not reproduced on purpose: cycle charges, the stack frame and `ra` save of the section lookup,
//! `HI`/`LO` after the multiplies, and the scratch values the old bodies left in registers.

use crate::abi::ret;
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::world::world_script_cache;
use ssx3_game_base::wscript_state::{read_cache, read_cache_entry};

type R<T> = Result<T, Unwound>;

/// `tWScriptCache_GetTableEntry(cache, index)` (0x3adc50): the entry of a section's cache.
const GET_TABLE_ENTRY: u32 = 0x003a_dc50;

// --- Guest layouts. --------------------------------------------------------------------------

/// The object's script.
const OBJ_SCRIPT: u32 = 0x88;
/// The script's id (`-1`: none; the slot row is `id >> 8`).
const SCRIPT_ID: u32 = 0x8;
/// The slot table's rows.
const TABLE_ROWS: u32 = 0x1c;
/// The size of a slot row.
const ROW_SIZE: u32 = 0x18;
/// The answer for "no slot" (the all-ones register).
const NO_SLOT: u32 = u32::MAX;

/// The table's array of section caches (`WScriptCache::entries`; fixtures only).
#[cfg(test)]
const SCRIPTS_CACHES: u32 = 0x4;
/// The size of a section cache (fixtures only).
#[cfg(test)]
const CACHE_SIZE: u32 = 0xc;

// --- Helpers. --------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Call the guest function at `f`; the whole 64-bit `v0` it left.
fn gcall64(c: &mut Cpu, f: u32, a: impl AsRef<[u32]>) -> R<u64> {
    gcall(c, f, a)?;
    Ok(c.g[V0][0])
}

// --- The lookups. ----------------------------------------------------------------------------

/// `int tWScriptCache_GetObjectSlot(sEntry* entry, Object* obj, int class)` (0x3ad120): the word
/// of slot `class` in the row `id >> 8` of the entry's slot table, where `id` is the id of the
/// object's script; all ones when the object has no script, the entry no table or the script no
/// id.
pub fn wscript_cache_get_object_slot(c: &mut Cpu, entry: u32, obj: u32, class: u32) -> u32 {
    let script = rd32(c, obj.wrapping_add(OBJ_SCRIPT));
    if script == 0 {
        return NO_SLOT;
    }
    let table = read_cache_entry(c, entry, |e| e.script_header);
    if table == 0 {
        return NO_SLOT;
    }
    let id = rd32(c, script.wrapping_add(SCRIPT_ID));
    if id == u32::MAX {
        return NO_SLOT;
    }
    let rows = rd32(c, table.wrapping_add(TABLE_ROWS));
    let row = rows.wrapping_add((id >> 8).wrapping_mul(ROW_SIZE));
    rd32(c, row.wrapping_add(class << 2))
}

/// `ScriptFunc* World_GetSectionScriptFunc(World* world, int* handle)` (0x3a6d18):
/// `tWScriptCache_GetTableEntry` of the section cache the handle cell's low byte names, with the
/// other 24 bits as the index; its whole 64-bit answer.
pub fn world_get_section_script_func(c: &mut Cpu, world: u32, handle: u32) -> R<u64> {
    let cell = rd32(c, handle);
    let scripts = world_script_cache(c, world);
    let cache = read_cache(c, scripts).entry_addr(cell & 0xff);
    gcall64(c, GET_TABLE_ENTRY, [cache, cell >> 8])
}

// --- Adapters. -------------------------------------------------------------------------------

fn a_world_get_section_script_func(c: &mut Cpu) {
    adapt(c, e_world_get_section_script_func)
}

fn e_world_get_section_script_func(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_get_section_script_func(c, a.w(0), a.w(1))?))
}

fn a_wscript_cache_get_object_slot(c: &mut Cpu) {
    adapt(c, e_wscript_cache_get_object_slot)
}

fn e_wscript_cache_get_object_slot(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(wscript_cache_get_object_slot(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )))
}

/// Every replacement of this unit: (address, function, name).
/// World_GetSectionScriptFunc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_get_section_script_func(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a6d18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_get_section_script_func)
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
        if let Ok(v) = world_get_section_script_func(c, x0, x1) {
            c.g[V0][0] = v;
            c.g[RA][0] = ra;
            ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003a_6d18,
        a_world_get_section_script_func,
        "World_GetSectionScriptFunc",
    ),
    (
        0x003a_d120,
        a_wscript_cache_get_object_slot,
        "tWScriptCache_GetObjectSlot",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill, hold_live, maybe_stale};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::world::World;
    use ssx3_game_base::wscript_state::WScriptCacheEntry;

    /// The cache entry's script data (`WScriptCacheEntry::script_header`): the slot table.
    const ENTRY_TABLE: u32 = 0x8;

    /// The world's section script-cache table.
    const WORLD_SCRIPTS: u32 = 0x4;

    const SEEDS: u32 = 300;

    /// The gate of the fake `tWScriptCache_GetTableEntry` (the real body runs when it is off),
    /// its call counter, the whole 64-bit `v0` the wrappers store, the call index it unwinds at
    /// (all ones: none), the whole 64-bit answer and the journal of the call (the target and the
    /// two words the callee reads).
    const GATE: u32 = DATA + 0x83a0;
    const COUNTER: u32 = GATE + 4;
    const RESULT: u32 = GATE + 8;
    const UNWIND_AT: u32 = GATE + 0x10;
    const ANSWER: u32 = GATE + 0x18;
    const LOG: u32 = GATE + 0x20;
    const MAGIC: u32 = 0x5e0a_003a;

    /// The slot lookup's object, entry, script and slot table (0x200 bytes of junk each) and the
    /// rows the slot words are in.
    const OBJ: u32 = DATA + 0x2_0000;
    const ENTRY: u32 = DATA + 0x2_0200;
    const SCRIPT: u32 = DATA + 0x2_0400;
    const TABLE: u32 = DATA + 0x2_0600;
    const ROWS: u32 = DATA + 0x2_0800;

    /// The section lookup's world, script table, 256 caches (`0xc00` bytes), handle cell, and for
    /// the real callee a cache's header and the function array behind it.
    const WORLD: u32 = DATA + 0x2_1000;
    const SCRIPTS: u32 = DATA + 0x2_1200;
    const CACHES: u32 = DATA + 0x2_1400;
    const HANDLE: u32 = DATA + 0x2_2200;
    const HEADER: u32 = DATA + 0x2_2400;
    const FUNCS: u32 = DATA + 0x2_2800;

    /// What the fake answers: all ones, a value that is `-1` only as a 32-bit word, the same
    /// with junk above it, a zero low word under ones, ordinary and negative words, a pointer
    /// and junk.
    const WIDE: [u64; 10] = [
        u64::MAX,
        0x0000_0000_ffff_ffff,
        0x1234_5678_ffff_ffff,
        0xffff_ffff_0000_0000,
        0xffff_ffff_8000_1234,
        0,
        0x0000_0000_0090_1234,
        0xdead_beef_0000_0001,
        0x0102_0304_a5b6_c7d8,
        0xffff_ffff_0000_0100,
    ];
    /// The call index the fake unwinds at, by seed (two in three: none).
    const UNWIND: [u32; 3] = [u32::MAX, u32::MAX, 0];

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    /// A 32-bit argument as a register: sign-extended (as compiled callers leave it),
    /// zero-extended, or with junk above it (nothing here reads the upper word).
    fn reg(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 3 {
            0 => sx(v),
            1 => v as u64,
            _ => ((r.next_u32() as u64) << 32) | v as u64,
        }
    }

    /// A base whose field `off` bytes on wraps the address space to a low address (0, 4, ...).
    fn wrapped(off: u32, r: &mut Rng) -> u32 {
        0u32.wrapping_sub(off)
            .wrapping_add(4 * (r.next_u32() % (off / 4)))
    }

    /// The fake `tWScriptCache_GetTableEntry` (0x3adc50): journals the target and the two words
    /// the callee reads (`a0` as an address, `a1` as an index), answers the whole register of
    /// the script, returns or unwinds. With its gate off the real body runs.
    fn fake_table_entry(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let at = LOG + 0x10 * (n % 8);
        c.bus.write32(at, GET_TABLE_ENTRY);
        c.bus.write32(at + 4, c.g[A0][0] as u32);
        c.bus.write32(at + 8, c.g[A1][0] as u32);
        c.g[V0][0] = c.bus.read64(ANSWER);
        let ra = c.g[RA][0] as u32;
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            0xdead_0000 | (n << 4)
        } else {
            ra
        };
    }

    /// Hook the fake into the override slot (once per process) and gate it on for this machine.
    fn arm(c: &mut Cpu) {
        hook(0x003a_dc50, fake_table_entry);
        c.bus.write32(GATE, MAGIC);
    }

    /// The slot lookup's fixture. `seed % 16` picks the case: no script (0), no table (1), id
    /// `-1` (2), the largest row (3), a field at the wrapped end of the address space (6..=9:
    /// script pointer, table pointer, id, rows), aliases (10: the script is the entry, so its id
    /// is the table pointer; 11: the script is the object; 12: the table is the entry; 13: the
    /// rows word is the id word, the class solves for the slot) and ordinary lookups (the rest).
    /// The class is any word; the rows word makes `rows + row * 0x18 + (class << 2)` land on a
    /// slot word of `ROWS` whatever the class and the row, so the sum wraps at 32 bits too.
    fn slot_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        const CLASSES: [u32; 12] = [
            0,
            1,
            5,
            7,
            0xffff_ffff,
            100,
            0x8000_0000,
            0x4000_0005,
            0x8000_0005,
            0xc000_0003,
            0x3fff_ffff,
            0x4000_0000,
        ];
        let kind = seed % 16;
        for base in [OBJ, ENTRY, SCRIPT, TABLE, ROWS] {
            fill(c, r, base, 0x80);
        }
        let (mut obj, mut entry, mut script, mut table) = (OBJ, ENTRY, SCRIPT, TABLE);
        match kind {
            6 => obj = wrapped(OBJ_SCRIPT, r),
            7 => entry = wrapped(ENTRY_TABLE, r),
            8 => script = wrapped(SCRIPT_ID, r),
            9 => table = wrapped(TABLE_ROWS, r),
            10 => script = ENTRY,
            11 => script = OBJ,
            12 => table = ENTRY,
            13 => table = SCRIPT - 0x14,
            _ => {}
        }
        let target = ROWS + 4 * (r.next_u32() % 0x80);
        let junk = r.next_u32();
        let word = pick(r, &[junk, junk | 0x8000_0000, 0xffff_ffff, 0, 0x7fff_ffff]);
        put32(c, target, word);
        put32(
            c,
            obj.wrapping_add(OBJ_SCRIPT),
            if kind == 0 { 0 } else { script },
        );
        put32(
            c,
            entry.wrapping_add(ENTRY_TABLE),
            if kind == 1 { 0 } else { table },
        );
        let junk = r.next_u32();
        let id = match kind {
            2 => 0xffff_ffff,
            3 => 0xffff_fffe,
            13 => junk & !3,
            _ => pick(
                r,
                &[
                    junk,
                    0,
                    0xff,
                    0x100,
                    0x0000_0405,
                    0x8000_0000,
                    0x7fff_ff00,
                    0x0012_3456,
                ],
            ),
        };
        if kind != 10 {
            put32(c, script.wrapping_add(SCRIPT_ID), id);
        }
        let id = c.bus.read32(script.wrapping_add(SCRIPT_ID));
        let row_offset = (id >> 8).wrapping_mul(ROW_SIZE);
        let class = if kind == 13 {
            (target.wrapping_sub(id).wrapping_sub(row_offset) >> 2) | (r.next_u32() & 0xc000_0000)
        } else {
            let class = if r.next_u32() % 4 == 0 {
                r.next_u32()
            } else {
                pick(r, &CLASSES)
            };
            let rows = target.wrapping_sub(row_offset).wrapping_sub(class << 2);
            put32(c, table.wrapping_add(TABLE_ROWS), rows);
            class
        };
        c.g[A0][0] = reg(r, entry);
        c.g[A1][0] = reg(r, obj);
        c.g[A2][0] = reg(r, class);
        // A live entry, except where it wraps the address space (7) or is the script too (10).
        if kind != 7 && kind != 10 {
            maybe_stale::<WScriptCacheEntry>(c, r, entry);
        }
    }

    /// No script, no table, id `-1`, the largest row, wrapped fields, aliased fields, and real
    /// lookups of any class in any row (the slot word's sign shows in the whole `v0`).
    #[test]
    fn wscript_cache_get_object_slot_boundary() {
        store_v0!(t, a_wscript_cache_get_object_slot);
        fakes::boundary_mapped(
            t,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e0a_0000 ^ 0x003a_d120, 0);
                c.pc = 0x003a_d120;
                c.bus.write64(RESULT, 0);
                slot_fixture(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The fake callee: the answer (the whole register) is the result, also unwound; the journal
    /// has the cache entry (the caches word plus 12 times the handle's low byte, wrapping) and
    /// the index (`handle >> 8`, logical) the callee reads. `seed % 12` picks the case: the
    /// world or the script table at the wrapped end of the address space (6, 7), the handle cell
    /// is the world's script-table word (8) or the table's caches word (9), and ordinary cells
    /// (the rest) over handles with every byte and the sign bit, junk caches pointers.
    #[test]
    fn world_get_section_script_func_boundary() {
        const HANDLES: [u32; 10] = [
            0,
            0xff,
            0x100,
            0x1234_56ab,
            0x8000_0000,
            0x8000_00ff,
            0xffff_ffff,
            0xffff_ff00,
            0x7fff_ffff,
            0x0000_0201,
        ];
        store_v0!(t, a_world_get_section_script_func);
        fakes::boundary(t, SEEDS, &|c, seed| {
            let mut r = fakes::machine(c, seed, 0x5e0a_0000 ^ 0x003a_6d18, 0);
            c.pc = 0x003a_6d18;
            arm(c);
            put32(c, COUNTER, 0);
            c.bus.write64(RESULT, 0);
            c.bus.write64(ANSWER, WIDE[seed as usize % 10]);
            put32(c, UNWIND_AT, UNWIND[(seed as usize / 10) % 3]);
            let kind = seed % 12;
            for base in [WORLD, SCRIPTS, HANDLE] {
                fill(c, &mut r, base, 0x40);
            }
            let (mut world, mut scripts, mut cell) = (WORLD, SCRIPTS, HANDLE);
            match kind {
                6 => world = wrapped(WORLD_SCRIPTS, &mut r),
                7 => scripts = wrapped(SCRIPTS_CACHES, &mut r),
                8 => cell = WORLD + WORLD_SCRIPTS,
                9 => cell = SCRIPTS + SCRIPTS_CACHES,
                _ => {}
            }
            let junk = r.next_u32();
            let caches = pick(
                &mut r,
                &[
                    CACHES,
                    0,
                    0xffff_ff00,
                    0x8000_0000,
                    0x7fff_fff4,
                    0xffff_fff4,
                    junk,
                ],
            );
            put32(c, world.wrapping_add(WORLD_SCRIPTS), scripts);
            put32(c, scripts.wrapping_add(SCRIPTS_CACHES), caches);
            if kind != 8 && kind != 9 {
                let junk = r.next_u32();
                let handle = if r.next_u32() % 3 == 0 {
                    junk
                } else {
                    pick(&mut r, &HANDLES)
                };
                put32(c, cell, handle);
            }
            // Not where the handle is a word of the world, or the world's address wraps.
            if kind != 6 && kind != 8 {
                hold_live::<World>(c, WORLD);
            }
            c.g[A0][0] = reg(&mut r, world);
            c.g[A1][0] = reg(&mut r, cell);
        });
    }

    /// The real `tWScriptCache_GetTableEntry` behind both: any section byte and index (the
    /// function array's base solves for the word), a cache of another type (answer 0), junk in
    /// the other caches. Both sides see the same answer, so a register the callee read besides
    /// `a0` and `a1` (the old body's `a2` and `a3` against `gcall`'s zeros) would show.
    #[test]
    fn world_get_section_script_func_real_callee_boundary() {
        store_v0!(t, a_world_get_section_script_func);
        fakes::boundary(t, SEEDS, &|c, seed| {
            let mut r = fakes::machine(c, seed, 0x5e0a_0001 ^ 0x003a_6d18, 0);
            c.pc = 0x003a_6d18;
            c.bus.write64(RESULT, 0);
            for (base, words) in [(WORLD, 0x40), (SCRIPTS, 0x40), (CACHES, 0x300)] {
                fill(c, &mut r, base, words);
            }
            fill(c, &mut r, HEADER, 0x40);
            fill(c, &mut r, FUNCS, 0x100);
            put32(c, WORLD + WORLD_SCRIPTS, SCRIPTS);
            hold_live::<World>(c, WORLD);
            put32(c, SCRIPTS + SCRIPTS_CACHES, CACHES);
            let junk = r.next_u32();
            let handle = pick(
                &mut r,
                &[
                    0,
                    0xff,
                    0x100,
                    0x1234_56ab,
                    0x8000_0000,
                    0x8000_00ff,
                    0xffff_ffff,
                    0x7fff_ffff,
                    0x0000_0201,
                    junk,
                ],
            );
            let entry = CACHES + (handle & 0xff) * CACHE_SIZE;
            let ty = pick(&mut r, &[3u16, 3, 3, 3, 0, 2, 4, 0x8003, 0xfffd]);
            c.bus.write16(entry, ty);
            put32(c, entry + 8, HEADER);
            let target = FUNCS + 4 * (r.next_u32() % 0x100);
            put32(c, HEADER + 0x3c, target.wrapping_sub((handle >> 8) << 2));
            let junk = r.next_u32();
            let word = pick(&mut r, &[junk, junk | 0x8000_0000, 0xffff_ffff, 0]);
            put32(c, target, word);
            put32(c, HANDLE, handle);
            c.g[A0][0] = reg(&mut r, WORLD);
            c.g[A1][0] = reg(&mut r, HANDLE);
            maybe_stale::<WScriptCacheEntry>(c, &mut r, entry);
        });
    }
}
