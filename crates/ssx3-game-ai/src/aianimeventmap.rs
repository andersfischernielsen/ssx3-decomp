//! `src/ai/aianimeventmap.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-aianimeventmap-1`): the AI animation event map.
//!
//! The map object (0x6d4 bytes, allocated by `Create`, kept in the global at `gp + 0xd0c`) and
//! the static event table (`.data`, 12-byte entries) stay where the register-level code reads
//! them, through named offsets. The object is a table of word-sized "ranges" indexed by event
//! id: `{ i16 start; i16 count; }` at `self + 4 * id`.
//!
//! Calls into code that is still register-level (the allocator, `operator delete`, the
//! constructor, the game's random generator) are `gcall`s by address so the call logs match the
//! old bodies'. Plain integer arithmetic only: no floats here.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, the stack copy of
//! the event table (the constructor reads the table in place, from a snapshot taken first, as
//! the old body read its stack copy), the scratch registers the old bodies left behind, and the
//! `break` the old `PickAnim` ran in a delay slot when the total weight is zero (the old Rust
//! body never trapped there either).

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

/// The game's random generator (`AIrand`): no arguments, the number in `v0`.
const RAND_NEXT_GAME: u32 = 0x0031_7810;

// --- Guest data. -------------------------------------------------------------------------------

/// The event-id table, 472 words (`0x490000 - 0x62a0`): the id of each event slot, ascending.
const ID_TABLE: u32 = 0x0048_9d60;
const ID_TABLE_WORDS: u32 = 0x1d8;
/// The id the table scan starts from (no real id).
const ID_NONE: u32 = 0x1b6;
/// The map object: its size and the allocation tag (`0x490000 - 0x5b30`).
const MAP_SIZE: u32 = 0x6d4;
const MAP_TAG: u32 = 0x0048_a4d0;
/// Per id, at `self + 4 * id`: the first slot (`start`) and, at `+2`, the number of slots.
const RANGE_START: u32 = 0x0;
const RANGE_COUNT: u32 = 0x2;
/// The ids the clear loop covers (`0x1b5`): ids `0..=0x1b4`.
const CLEARED_IDS: u32 = 0x1b5;
/// The global slot of the map (`gp + 0xd0c`).
const GP_MAP: u32 = 0xd0c;

/// The event entries (`D_00449960`, 12 bytes each): the animation value, the weight and the
/// flags (the old Rust body's names for the last two were swapped).
const ENTRIES: u32 = 0x0044_9960;
const ENTRY_SIZE: u32 = 0xc;
const ENTRY_ANIM: u32 = 0x0;
const ENTRY_WEIGHT: u32 = 0x4;
const ENTRY_FLAGS: u32 = 0x8;

// --- The map. ----------------------------------------------------------------------------------

/// `void AIAnimEventMap_ctor(AIAnimEventMap *self)` (0x3115e0): clear the count half of the
/// first 437 ranges, then walk the id table: the first time an id appears its range's `start`
/// is the slot index, and every slot adds one to the id's `count`.
pub fn ai_anim_event_map_ctor(c: &mut Cpu, this: u32) {
    // The old body copied the table to its stack first: read it all before writing the map.
    let ids: Vec<u32> = (0..ID_TABLE_WORDS)
        .map(|i| c.lw(ID_TABLE.wrapping_add(i * 4)) as u32)
        .collect();
    for id in 0..CLEARED_IDS {
        c.sh(this.wrapping_add(id * 4 + RANGE_COUNT), 0);
    }
    let mut last = ID_NONE;
    for (slot, &id) in ids.iter().enumerate() {
        if id != last {
            last = id;
            c.sh(this.wrapping_add(id << 2 | RANGE_START), slot as u64);
        }
        let count_at = this.wrapping_add((last << 2).wrapping_add(RANGE_COUNT));
        let n = (c.lhu(count_at) as u32).wrapping_add(1);
        c.sh(count_at, n as u64);
    }
}

/// `AIAnimEventMap *AIAnimEventMap_Create(void)` (0x311870): allocate the map, store it in the
/// global (`gp + 0xd0c`) and construct it.
pub fn ai_anim_event_map_create(c: &mut Cpu) -> R<()> {
    let map = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, MAP_SIZE, MAP_TAG, 0, 0)?;
    let gp = c.g[GP][0] as u32;
    c.sw(gp.wrapping_add(GP_MAP), map as u64);
    call_ai_anim_event_map_ctor(c, map)?;
    Ok(())
}

/// `void AIAnimEventMap_Destroy(void)` (0x3118a8): delete the global map and clear the slot.
pub fn ai_anim_event_map_destroy(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let map = c.lw(gp.wrapping_add(GP_MAP)) as u32;
    ssx3_game_mem::delete::call_builtin_delete_a(c, map)?;
    c.sw(gp.wrapping_add(GP_MAP), 0);
    Ok(())
}

/// `int AIAnimEventMap_PickAnim(Ranges *t, int idx, uint mask)` (0x311710): pick an animation
/// for an event. The range `t[idx]` selects event entries `start .. start + count`; a count of
/// one returns that entry; else a weighted random choice among the entries whose flags contain
/// all of `mask` (`AIrand() % total weight`, walking down the weights), and the range's last
/// entry if the walk is not stopped. `mask` is the whole 64-bit register: the old body compared
/// it whole against the sign-extended flags.
pub fn ai_anim_event_map_pick_anim(c: &mut Cpu, t: u32, idx: u32, mask: u64) -> R<u32> {
    let range = t.wrapping_add(idx << 2);
    let count = c.lh(range.wrapping_add(RANGE_COUNT)) as i16;
    let start = c.lh(range.wrapping_add(RANGE_START)) as i16 as i32;
    let entry = |i: i32| ENTRIES.wrapping_add((i as u32).wrapping_mul(ENTRY_SIZE));
    let matches = |c: &mut Cpu, e: u32| c.lw(e.wrapping_add(ENTRY_FLAGS)) & mask == mask;

    if count == 1 {
        return Ok(c.lw(entry(start).wrapping_add(ENTRY_ANIM)) as u32);
    }
    let end = start.wrapping_add(count as i32);

    // The total weight of the matching entries.
    let mut total = 0u32;
    if start < end {
        for i in start..end {
            let e = entry(i);
            if matches(c, e) {
                total = total.wrapping_add(c.lw(e.wrapping_add(ENTRY_WEIGHT)) as u32);
            }
        }
    }

    // r = AIrand() % total (unsigned; a zero total leaves r = AIrand(): the divide did not trap).
    let n = gcall(c, RAND_NEXT_GAME, NO_ARGS)?;
    let mut left = (if total == 0 { n } else { n % total }) as i32;

    // Walk down the weights; the first entry that brings it to zero or below wins.
    if start < end {
        for i in start..end {
            let e = entry(i);
            if matches(c, e) {
                let w = c.lw(e.wrapping_add(ENTRY_WEIGHT)) as u32;
                left = left.wrapping_sub(w as i32);
                if left <= 0 {
                    return Ok(c.lw(e.wrapping_add(ENTRY_ANIM)) as u32);
                }
            }
        }
    }
    // None reached: the range's last entry.
    Ok(c.lw(entry(end.wrapping_sub(1)).wrapping_add(ENTRY_ANIM)) as u32)
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a
/// callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ai_anim_event_map_ctor(c: &mut Cpu) {
    adapt(c, e_ai_anim_event_map_ctor)
}

fn e_ai_anim_event_map_ctor(c: &mut Cpu, a: &Args) -> Done {
    ai_anim_event_map_ctor(c, a.w(0));
    Ok(Out::VOID)
}

fn a_ai_anim_event_map_create(c: &mut Cpu) {
    adapt(c, e_ai_anim_event_map_create)
}

fn e_ai_anim_event_map_create(c: &mut Cpu, _: &Args) -> Done {
    ai_anim_event_map_create(c)?;
    Ok(Out::VOID)
}

fn a_ai_anim_event_map_destroy(c: &mut Cpu) {
    adapt(c, e_ai_anim_event_map_destroy)
}

fn e_ai_anim_event_map_destroy(c: &mut Cpu, _: &Args) -> Done {
    ai_anim_event_map_destroy(c)?;
    Ok(Out::VOID)
}

fn a_ai_anim_event_map_pick_anim(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ai_anim_event_map_pick_anim(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    if let Ok(v) = r {
        set_ret(c, v);
        done(c, ra, Ok(()));
    }
}

/// The replacements of this unit: (address, adapter, name).
/// AIAnimEventMap_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_anim_event_map_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003115e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_anim_event_map_ctor)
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
        ai_anim_event_map_ctor(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// AIAnimEventMap_Create called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ai_anim_event_map_create(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00311870;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ai_anim_event_map_create)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = ai_anim_event_map_create(c);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_15e0, a_ai_anim_event_map_ctor, "AIAnimEventMap_ctor"),
    (
        0x0031_1870,
        a_ai_anim_event_map_create,
        "AIAnimEventMap_Create",
    ),
    (
        0x0031_18a8,
        a_ai_anim_event_map_destroy,
        "AIAnimEventMap_Destroy",
    ),
    (
        0x0031_1710,
        a_ai_anim_event_map_pick_anim,
        "AIAnimEventMap_PickAnim",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::sx;

    /// The gate word of this unit's fakes, its magic, and where the wrappers store `v0`.
    const GATE: u32 = DATA + 0x6060;
    const MAGIC: u32 = 0x5e07_0006;
    const RES: u32 = DATA + 0x6068;
    /// What the faked allocator hands out; the map objects and range tables of the fixtures.
    const NEWMEM: u32 = DATA + 0x1_8000;
    const OBJ: u32 = DATA + 0x1_0000;
    const RANGES: u32 = DATA + 0x2_0000;
    const SEEDS: u32 = 300;

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, NEWMEM);
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, 0);
    }

    fn fake_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, 0);
    }

    fn arm(c: &mut Cpu) {
        hook(0x0031_7d70, fake_alloc);
        hook(0x0031_7e50, fake_delete);
        hook(0x0031_15e0, fake_ctor);
        c.bus.write32(GATE, MAGIC);
    }

    fn run(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        gated: bool,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0006 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                if gated {
                    arm(c);
                }
                c.bus.write64(RES, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The constructor: random ids below 0x1b6 (the last slot of the map is outside the cleared
    /// part), runs of equal ids (the "same" skip) and the sentinel id 0x1b6 itself; a stale
    /// pointer's junk upper half in `a0` is not part of the argument.
    #[test]
    fn ai_anim_event_map_ctor_boundary() {
        run(
            a_ai_anim_event_map_ctor,
            0x0031_15e0,
            SEEDS,
            false,
            &|c, r, seed| {
                let mut id = r.next_u32() % 0x1b5;
                for i in 0..ID_TABLE_WORDS {
                    id = match (i + seed) % 9 {
                        0 => ID_NONE,
                        1 | 2 => id,
                        _ => r.next_u32() % 0x1b5,
                    };
                    c.bus.write32(ID_TABLE + i * 4, id);
                }
                fill(c, r, OBJ, 0x1c0);
                c.g[A0][0] = OBJ as u64;
            },
        );
    }

    /// Create: the allocator and the constructor are faked (the constructor has its own test).
    #[test]
    fn ai_anim_event_map_create_boundary() {
        run(
            a_ai_anim_event_map_create,
            0x0031_1870,
            SEEDS,
            true,
            &|c, r, _| {
                let gp = c.g[GP][0] as u32;
                c.bus.write32(gp.wrapping_add(GP_MAP), r.next_u32());
            },
        );
    }

    /// Destroy: the delete is faked; a null and a non-null map in the global.
    #[test]
    fn ai_anim_event_map_destroy_boundary() {
        run(
            a_ai_anim_event_map_destroy,
            0x0031_18a8,
            SEEDS,
            true,
            &|c, _, seed| {
                let gp = c.g[GP][0] as u32;
                c.bus
                    .write32(gp.wrapping_add(GP_MAP), if seed % 4 == 0 { 0 } else { OBJ });
            },
        );
    }

    fn pick_typed(c: &mut Cpu) {
        a_ai_anim_event_map_pick_anim(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    /// PickAnim: ranges of count 1 (direct pick), 0 and negative (empty sums; the last-entry
    /// fallback runs before the table), and 2..13 entries with flags that match the mask or
    /// not and small weights (zero and negative too), so the weighted walk returns early, runs
    /// off the end, or has a zero total; the real random generator with a random state. Some
    /// masks carry junk in the upper half of `a2` (the compare is 64-bit).
    #[test]
    fn ai_anim_event_map_pick_anim_boundary() {
        run(pick_typed, 0x0031_1710, 400, false, &|c, r, seed| {
            fill(c, r, 0x004f_f030, 8);
            let mask = [0u32, 1, 3, 4][(seed % 4) as usize];
            for i in 0..64u32 {
                let e = ENTRIES + 12 * i;
                let w = match r.next_u32() % 6 {
                    0 => 0,
                    1 => (r.next_u32() % 5).wrapping_neg(),
                    _ => r.next_u32() % 20,
                };
                c.bus.write32(e + ENTRY_WEIGHT, w);
                let flags = if r.next_u32() % 3 == 0 {
                    r.next_u32() & 7
                } else {
                    mask | (r.next_u32() & 8)
                };
                c.bus.write32(e + ENTRY_FLAGS, flags);
                c.bus.write32(e + ENTRY_ANIM, r.next_u32());
            }
            let t = RANGES + (r.next_u32() & 0xff0);
            let idx = r.next_u32() % 4;
            let start = r.next_u32() % 48;
            let count = match seed % 7 {
                0 => 1,
                1 => 0,
                2 => 0xffff,
                _ => 2 + r.next_u32() % 12,
            };
            let mask64 = if seed % 5 == 4 {
                mask as u64 | 0x1_0000_0000
            } else {
                sx(mask)
            };
            // A zero total weight over matching entries traps on the PS2 (`break` after the
            // divide: never reached in the game), and the generated twin's divide leaves a stale
            // HI there: keep the fixture away from it by raising the first matching weight.
            let end = start as i32 + count as u16 as i16 as i32;
            let matching: Vec<u32> = (start as i32..end.max(start as i32))
                .map(|i| ENTRIES + 12 * i as u32)
                .filter(|&e| sx(c.bus.read32(e + ENTRY_FLAGS)) & mask64 == mask64)
                .collect();
            if count as u16 as i16 != 1 && !matching.is_empty() {
                let total = matching
                    .iter()
                    .fold(0u32, |a, &e| a.wrapping_add(c.bus.read32(e + ENTRY_WEIGHT)));
                if total == 0 {
                    let w = c.bus.read32(matching[0] + ENTRY_WEIGHT);
                    c.bus.write32(matching[0] + ENTRY_WEIGHT, w.wrapping_add(1));
                }
            }
            c.bus.write16(t + 4 * idx, start as u16);
            c.bus.write16(t + 4 * idx + 2, count as u16);
            c.g[A0][0] = t as u64;
            c.g[A1][0] = idx as u64;
            c.g[A2][0] = mask64;
        });
    }
}
