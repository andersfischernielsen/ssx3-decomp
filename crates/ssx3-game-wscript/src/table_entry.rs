//! Script-cache table lookup, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-script-table-entry`): `tWScriptCache_GetTableEntry` (the script function a section's
//! cache holds for an index).
//!
//! The cache record is typed state (`ssx3_game_base::wscript_state::WScriptCacheEntry`, issue
//! #407): one `read_cache_entry` takes its state (ready is 3) and its script data. The script
//! image (the data header) and its entry array (`+0x3c`) stay in guest RAM, through named
//! offsets.
//!
//! Widths: both arguments are consumed as 32-bit words. `a0` only as the entry's address (`as
//! u32`), `a1` only as `sll a1, 2` (bits 30 and 31 of the index drop out; the sum with the array
//! pointer wraps at 32 bits). The answer is a `lw` result (sign-extended into the whole register)
//! or `daddu v0, zero, zero`, so `set_ret` is exact for both.
//!
//! The only caller is the `jal` in `World_GetSectionScriptFunc` (0x3a6d3c, the one `jal`/`j` to
//! 0x3adc50 in the executable, and no data word holds the address): it restores `ra` and returns,
//! reading nothing the lookup left behind besides `v0`.
//!
//! Not reproduced on purpose: cycle charges, and the scratch the old body left in `v1` (the
//! halfword, or the entry's address) and `a0` (the array pointer). The old body read the data
//! word (`lw v0, 8(a0)` in the delay slot of the `beql`) only when the state is ready; the typed
//! read takes both fields at once, which nothing can observe.

use crate::abi::{arg, ret, set_ret};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::wscript_state::read_cache_entry;

// --- Guest layouts. --------------------------------------------------------------------------

/// The state of a cache whose data is loaded.
const STATE_READY: i16 = 3;
/// The data header's array of script functions.
const DATA_ENTRIES: u32 = 0x3c;

// --- The lookup. -----------------------------------------------------------------------------

/// `void* tWScriptCache_GetTableEntry(tWScriptCache* cache, int index)` (0x3adc50): entry
/// `index` of the data header's array when the cache is ready; null otherwise. The data pointer
/// is not checked for null.
pub fn wscript_cache_get_table_entry(c: &mut Cpu, cache: u32, index: u32) -> u32 {
    let (state, data) = read_cache_entry(c, cache, |e| (e.state, e.script_header));
    if state != STATE_READY {
        return 0;
    }
    let entries = c.lw(data.wrapping_add(DATA_ENTRIES)) as u32;
    c.lw(entries.wrapping_add(index << 2)) as u32
}

// --- Adapters. -------------------------------------------------------------------------------

fn a_wscript_cache_get_table_entry(c: &mut Cpu) {
    let v = wscript_cache_get_table_entry(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

/// Every replacement of this unit: (address, function, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x003a_dc50,
    a_wscript_cache_get_table_entry,
    "tWScriptCache_GetTableEntry",
)];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, Rng, fakes, fill, maybe_stale};
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::wscript_state::WScriptCacheEntry;

    /// 32 combinations of table kind and index kind times the 12 cache states.
    const SEEDS: u32 = 384;

    /// The gate word (the journal is armed by this module's setup only), and the whole 64-bit
    /// `v0` the wrappers store.
    const GATE: u32 = DATA + 0x83b0;
    const RESULT: u32 = GATE + 8;
    const MAGIC: u32 = 0x5e0a_003b;

    /// The cache record, its data header and the entry array (0x800 words).
    const CACHE: u32 = DATA + 0x9_0000;
    const HEADER: u32 = DATA + 0x9_0200;
    const ENTRIES: u32 = DATA + 0x9_1000;

    /// The states that are not ready: zero, other small states, a halfword that is 3 only when
    /// zero-extended (`0x8003`), minus 3, and 3 in the high byte.
    const NOT_READY: [u16; 6] = [0, 2, 4, 0x8003, 0xfffd, 0x0300];

    fn journal(c: &mut Cpu) {
        assert_eq!(c.bus.read32(GATE), MAGIC, "journal not armed");
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old(c: &mut Cpu) {
        ssx3_ee::s13::f_003adc50__generated(c);
        journal(c);
    }

    fn typed(c: &mut Cpu) {
        a_wscript_cache_get_table_entry(c);
        journal(c);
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

    /// Branches and inputs the fixtures reach (`seed % 12` is the cache state, `seed / 12 % 8`
    /// the layout, `seed / 96 % 4` the index):
    /// - state ready (six seeds in twelve, the halfword beside it nonzero junk) and not ready
    ///   (each of `NOT_READY` once per twelve, with a complete table behind the cache, so a body
    ///   that went on would answer a nonzero entry);
    /// - layouts: plain; the header through the uncached mirror (`0xa...`); a null header (the
    ///   array pointer is read at `0x3c`); a header whose `+0x3c` wraps the address space to a low
    ///   address; the entry through the `0x2...` mirror; the entry address wrapping to a low
    ///   address; the cache record and the header the same block; the cache in the uncached
    ///   mirror;
    /// - indexes: small; with bit 30, bit 31 or both set (`sll` drops them); negative; edge
    ///   values (`0x1fff_ffff`, `0x2000_0000`, ...);
    /// - the entry word: junk, negative junk, all ones, zero, a pointer, the sign bit alone, the
    ///   largest positive word (the answer is a sign-extended `lw` as a whole register);
    /// - `a0` and `a1` zero-extended, sign-extended and with junk above.
    ///
    /// Not reachable: the state halfword of a cache at the end of the address space (`cache + 8`
    /// wraps only where nothing is mapped, so the state reads as 0 and the answer is null).
    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e0a_0000 ^ 0x003a_dc50, 0);
        c.pc = 0x003a_dc50;
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        fill(c, &mut r, CACHE, 0x40);
        fill(c, &mut r, HEADER, 0x40);
        fill(c, &mut r, ENTRIES, 0x800);

        let q = seed / 12;
        let state = match seed % 12 {
            0..=5 => 3,
            n => NOT_READY[n as usize - 6],
        };
        let layout = q % 8;
        let small = r.next_u32() % 0x7f0;
        let index = match (q / 8) % 4 {
            0 => small,
            1 => pick(&mut r, &[0x4000_0000u32, 0x8000_0000, 0xc000_0000]) | small,
            2 => u32::MAX - r.next_u32() % 8,
            _ => pick(
                &mut r,
                &[
                    0,
                    1,
                    0x7ff,
                    0x1fff_ffff,
                    0x2000_0000,
                    0x3fff_ffff,
                    0x8000_0000,
                ],
            ),
        };

        // Where the entry word lives, and the array pointer that makes `array + (index << 2)`
        // land on it (whatever the index, the sum wraps at 32 bits).
        let slot = ENTRIES + 4 * (r.next_u32() % 0x800);
        let target = match layout {
            4 => 0x2000_0000 | slot,
            5 => 4 * (r.next_u32() % 0x40),
            _ => slot,
        };
        let entries = target.wrapping_sub(index << 2);
        let (cache, data, entries_cell) = match layout {
            1 => (CACHE, 0xa000_0000 | HEADER, HEADER + 0x3c),
            2 => (CACHE, 0, 0x3c),
            3 => {
                let low = 4 * (r.next_u32() % 0xf);
                (CACHE, 0u32.wrapping_sub(0x3c).wrapping_add(low), low)
            }
            6 => (CACHE, CACHE, CACHE + 0x3c),
            7 => (0xa000_0000 | CACHE, HEADER, HEADER + 0x3c),
            _ => (CACHE, HEADER, HEADER + 0x3c),
        };

        let junk = r.next_u32();
        let word = pick(
            &mut r,
            &[
                junk,
                junk | 0x8000_0000,
                0xffff_ffff,
                0,
                0x0090_1234,
                0x8000_0000,
                0x7fff_ffff,
            ],
        );
        c.bus.write16(CACHE, state);
        c.bus.write16(CACHE + 2, (r.next_u32() as u16) | 1);
        c.bus.write32(CACHE + 8, data);
        c.bus.write32(entries_cell, entries);
        c.bus.write32(target, word);
        c.g[A0][0] = reg(&mut r, cache);
        c.g[A1][0] = reg(&mut r, index);
        // A live record, except through the uncached mirror (7: the object is keyed by `CACHE`).
        if layout != 7 {
            maybe_stale::<WScriptCacheEntry>(c, &mut r, CACHE);
        }
    }

    #[test]
    fn wscript_cache_get_table_entry_boundary() {
        fakes::boundary_mapped(old, typed, SEEDS, &setup, fakes::kernel_map, &[]);
    }
}
