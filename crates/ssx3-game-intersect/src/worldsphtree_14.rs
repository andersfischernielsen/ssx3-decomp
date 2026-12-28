//! The vertical probe of the spatial hash and two small functions, native.
//!
//! * `Nash_ProbeVertical(nash, pos, out_p, out_n)` (`0x3369d8`): a vertical `CollSegment` from
//!   `pos.z - 100000` to `pos.z + 100000` at `(pos.x, pos.y)`, collided with what is in the point's
//!   column (`cell_walk`), and the hit whose z is nearest to `pos.z` copied to `out_p`/`out_n`
//!   (ties go by the hit's two object keys).
//! * `AIFwdDiffCacheEntry_ctor(this)` (`0x340970`): the three member arrays are built by empty
//!   element constructors: nothing is written, `this` comes back.
//! * `Boost_v01(this, flags)` (`0x3415a8`, the deleting destructor): the vtable word (`+0xc`) is
//!   put back to the base class's table, then `WorldObj_dtor(this, flags)`.
//!
//! The hash is typed (`ssx3_game_base::nash`): its collision cache is read through `read_hash`.
//! The buffers the callees read (the query, the two segment vectors, the hit array) are at the old
//! frame's address and offsets. `pos.z` is read again after the walk (the first read only makes
//! the segment). `this` and `flags` of the destructor are kept whole; every other argument is
//! addressed by its low word.
//!
//! The probe parameter is `t = (z + 20 - lo) / (hi - lo)`, clamped as the old body does (`0 <= t`:
//! `min(t, 1)`, else `0`). It is about `0.5` for an ordinary `z` and `1` where `z - 100000` and
//! `z + 100000` round onto the same float (the division by zero); a `t < 0` is not reachable by
//! any `z` the tests build, but the branch is kept. `CollSegment_ctor` takes it in `f12`.
//!
//! Not reproduced on purpose: cycle charges, the frame's saved registers and spills, the FPU
//! registers and the condition flag the old bodies leave, the registers the callees do not read
//! and the `v0` of the void functions.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::cell_walk::collide_column;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::read_hash;

type R<T> = Result<T, Unwound>;

// --- Guest functions. ------------------------------------------------------------------------

/// `Nash_ProbeVertical(grid, pos, out_p, out_n) -> hit`.
const PROBE_VERTICAL: u32 = 0x0033_69d8;
/// `AIFwdDiffCacheEntry_ctor(this) -> this`.
const CACHE_ENTRY_CTOR: u32 = 0x0034_0970;
/// `Boost_v01(this, flags)`.
const BOOST_V01: u32 = 0x0034_15a8;
/// `CollSegment_ctor(this, p0, p1, state)` with the parameter in `f12`.
const SEGMENT_CTOR: u32 = 0x0032_e100;
/// `WorldObj_dtor(this, flags)`.
const WORLD_OBJ_DTOR: u32 = 0x0034_fbf0;

// --- Guest layouts. --------------------------------------------------------------------------

/// The word of the hash that the probe hands on: its collision cache (the test fixtures' offset).
#[cfg(test)]
const GRID_HINT: u32 = 0xa4;
/// The probe position: x, y, z floats.
const POS_Z: u32 = 0x08;
/// The segment's range along z, and the height above `pos.z` the probe parameter is taken at.
const RANGE: FpuF32 = FpuF32(0x47c3_5000);
const PROBE_HEIGHT: FpuF32 = FpuF32(0x41a0_0000);
/// The Nash frame (the old body's): the `CollSegment` at `+0`, the query (it reuses the first
/// segment vector's place) at `+0xb0`, the second segment vector at `+0xc0`, the hit records
/// (`0x80` bytes, up to `MAX_HITS`) and the hit count.
const NASH_FRAME: u32 = 0x2190;
const QUERY: u32 = 0xb0;
const VEC_B: u32 = 0xc0;
const HITS: u32 = 0xd0;
const HIT_COUNT: u32 = 0x20d0;
const MAX_HITS: u32 = 0x40;
/// A hit record: `p` and `n` quadwords, the z of the contact, two object pointers.
const HIT_SIZE_SHIFT: u32 = 7;
const HIT_NORMAL: u32 = 0x10;
const HIT_Z: u32 = 0x08;
const HIT_OBJECT_A: u32 = 0x50;
const HIT_OBJECT_B: u32 = 0x54;
/// The word of object A, and of object B, a tie between two hits is broken by.
const OBJECT_A_KEY: u32 = 0x78;
const OBJECT_B_KEY: u32 = 0x150;
/// The base class's vtable (`WorldObj`), written to `+0xc` of the object by `Boost_v01`.
const OBJECT_VTABLE: u32 = 0x0c;
const BASE_VTABLE: u32 = 0x0049_14e0;

// --- Helpers. --------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn plus(a: u32, o: u32) -> u32 {
    a.wrapping_add(o)
}

/// Call the guest function at `f` with the argument registers as given (doublewords the old body
/// hands on unchanged).
fn call_raw(c: &mut Cpu, f: u32, a: [u64; 4]) -> R<()> {
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the old body's frame); `sp` is put
/// back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

// --- Nash_ProbeVertical. ---------------------------------------------------------------------

/// Whether the hit `cand`, at the same distance from `pos.z` as the best hit so far `best`, is
/// preferred: by the key of its object A when both have one (a hit without one loses to one with
/// one), else by the key of the object B of both (read through the pointers without a null
/// check).
fn prefers(c: &mut Cpu, cand: u32, best: u32) -> bool {
    let cand_a = rd32(c, plus(cand, HIT_OBJECT_A));
    if cand_a != 0 {
        let best_a = rd32(c, plus(best, HIT_OBJECT_A));
        if best_a == 0 {
            return true;
        }
        let cand_key = rd32(c, plus(cand_a, OBJECT_A_KEY));
        let best_key = rd32(c, plus(best_a, OBJECT_A_KEY));
        cand_key < best_key
    } else {
        if rd32(c, plus(best, HIT_OBJECT_A)) != 0 {
            return false;
        }
        let best_b = rd32(c, plus(best, HIT_OBJECT_B));
        let cand_b = rd32(c, plus(cand, HIT_OBJECT_B));
        let best_key = rd32(c, plus(best_b, OBJECT_B_KEY));
        let cand_key = rd32(c, plus(cand_b, OBJECT_B_KEY));
        cand_key < best_key
    }
}

/// `Nash_ProbeVertical`: whether a hit was found (then copied to `out_p` and `out_n`).
pub fn nash_probe_vertical(c: &mut Cpu, nash: u32, pos: u32, out_p: u32, out_n: u32) -> R<bool> {
    let z = FpuF32(rd32(c, plus(pos, POS_Z)));
    let lo = z - RANGE;
    let hi = z + RANGE;
    let t = ((z + PROBE_HEIGHT) - lo).div(hi - lo);
    let param = if FpuF32::ZERO.le(t) {
        t.min(FpuF32::ONE)
    } else {
        FpuF32::ZERO
    };
    framed(c, NASH_FRAME, |c, sp| {
        let x = rd32(c, pos);
        let y = rd32(c, plus(pos, 4));
        let query = plus(sp, QUERY);
        let top = plus(sp, VEC_B);
        for (vec, z) in [(query, lo), (top, hi)] {
            wr32(c, vec, x);
            wr32(c, plus(vec, 4), y);
            wr32(c, plus(vec, 8), z.0);
            wr32(c, plus(vec, 12), FpuF32::ONE.0);
        }
        c.f[12] = param.0;
        call_raw(c, SEGMENT_CTOR, [sx(sp), sx(query), sx(top), 2])?;

        // The query is built over the two vectors: the words it does not set (`+0x18`, `+0x1c`)
        // keep the second vector's z and w.
        let hint = read_hash(c, nash, |h| h.fwd_diff_cache);
        let hits = plus(sp, HITS);
        let count_at = plus(sp, HIT_COUNT);
        wr32(c, plus(query, 4), hits);
        wr32(c, plus(query, 8), MAX_HITS);
        wr32(c, plus(query, 0xc), count_at);
        wr32(c, plus(query, 0x14), hint);
        wr32(c, query, sp);
        wr32(c, plus(query, 0x10), 0);
        wr32(c, count_at, 0);
        collide_column(c, nash, pos, query)?;

        let count = rd32(c, count_at) as i32;
        if count == 0 {
            return Ok(false);
        }
        let z = FpuF32(rd32(c, plus(pos, POS_Z)));
        let hit = |i: u32| plus(hits, i.wrapping_shl(HIT_SIZE_SHIFT));
        let mut best = 0u32;
        let mut best_diff = (FpuF32(rd32(c, plus(hit(0), HIT_Z))) - z).abs();
        let mut i = 1i32;
        while i < count {
            let cand = hit(i as u32);
            let diff = (FpuF32(rd32(c, plus(cand, HIT_Z))) - z).abs();
            if diff.lt(best_diff) {
                best_diff = diff;
                best = i as u32;
            } else if diff.eq_s(best_diff) && prefers(c, cand, hit(best)) {
                best = i as u32;
            }
            i += 1;
        }
        let src = hit(best);
        let p = c.bus.read128(src);
        let n = c.bus.read128(plus(src, HIT_NORMAL));
        c.bus.write128(out_p, p);
        c.bus.write128(out_n, n);
        Ok(true)
    })
}

// --- AIFwdDiffCacheEntry_ctor and Boost_v01. --------------------------------------------------

/// `AIFwdDiffCacheEntry_ctor`: the member arrays' element constructors do nothing.
pub fn ai_fwd_diff_cache_entry_ctor(this: u64) -> u64 {
    this
}

/// `Boost_v01`: the base class's vtable, then the base destructor with the caller's flags.
pub fn boost_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    wr32(c, plus(this as u32, OBJECT_VTABLE), BASE_VTABLE);
    call_raw(c, WORLD_OBJ_DTOR, [this, flags, 0, 0])
}

// --- The override-table adapters. -------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_nash_probe_vertical(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = nash_probe_vertical(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    if let Ok(hit) = r {
        set_ret(c, hit as u32);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ai_fwd_diff_cache_entry_ctor(c: &mut Cpu) {
    let this = ai_fwd_diff_cache_entry_ctor(arg64(c, 0));
    c.g[V0][0] = this;
    ret(c);
}

fn a_boost_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = boost_v01(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (PROBE_VERTICAL, a_nash_probe_vertical, "Nash_ProbeVertical"),
    (
        CACHE_ENTRY_CTOR,
        a_ai_fwd_diff_cache_entry_ctor,
        "AIFwdDiffCacheEntry_ctor",
    ),
    (BOOST_V01, a_boost_v01, "Boost_v01"),
];

// --- Tests. ----------------------------------------------------------------------------------

/// Where the old walk of `Nash_ProbeVertical` has its frames, below the probe's own.
#[cfg(test)]
pub(crate) fn walk_frames() -> std::ops::Range<u32> {
    use crate::difftest::SP;
    SP - 0x4000..SP - NASH_FRAME
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::cells::put_margins;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_words};

    const SEEDS: u32 = 300;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x8150;
    const MAGIC: u32 = 0x5e0a_0015;

    /// The call counter, the call index at which a fake unwinds (`u32::MAX`: none), the callback
    /// bits and the "a fake unwound" flag; the result word; then the
    /// fakes' log: one 0x80-byte slot per call (a tag at +0x00, the registers the callee takes,
    /// whole, from +0x08, then the words the callee reads through its pointers from +0x38).
    const COUNTER: u32 = DATA + 0x30000;
    const UNWIND_AT: u32 = DATA + 0x30004;
    const MASK: u32 = DATA + 0x30008;
    const UNWOUND: u32 = DATA + 0x3000c;
    const RESULT: u32 = DATA + 0x30018;
    const LOG: u32 = DATA + 0x30100;
    const SLOT: u32 = 0x80;
    const SLOTS: u32 = 128;
    const REGS: u32 = 0x08;
    const EXTRA: u32 = 0x38;
    const TAG_PATCH: u64 = 1;
    const TAG_SEGMENT: u64 = 4;
    const TAG_DTOR: u64 = 5;
    /// The callback bits: a patch's callee changes the next root's cell (read after the call) and
    /// `pos.z` (read again after the walk); the segment constructor changes the hint and the first
    /// root's cell (both read after it).
    const N_NODE: u32 = 0x01;
    const N_POSZ: u32 = 0x02;
    const N_HINT: u32 = 0x04;
    const N_NODE0: u32 = 0x08;
    const N_ALL: u32 = 0x0f;

    /// `Cell_CollideInstance(query, patch)`.
    const COLLIDE_PATCH: u32 = 0x0033_5960;
    /// The hash: roots without children, each with the cell `CELLS + CELL_SIZE * k`, whose only item
    /// is the patch `PATCHES + PATCH_SIZE * k`. (The walk below a root is tested in `cell_walk`.)
    const NASH: u32 = DATA + 0x36000;
    const ROOT_SIZE: u32 = 0x14;
    const ROOT_CELL: u32 = 0x10;
    const LEAF_LEVEL: u32 = 11;
    const CELLS: u32 = DATA + 0x36100;
    const CELL_SIZE: u32 = 0x40;
    const CELL_PATCHES: u32 = 0x24;
    const PATCHES: u32 = DATA + 0x36500;
    const PATCH_SIZE: u32 = 0x10;
    /// The position, the two outputs, the number of hits each patch's callee adds, the hits it adds
    /// (`0x400` bytes per patch, `0x80` per hit) and the objects the hits point at.
    const POS: u32 = DATA + 0x36600;
    const OUTP: u32 = DATA + 0x36700;
    const OUTN: u32 = DATA + 0x36710;
    const SCRIPT: u32 = DATA + 0x36800;
    const HITSRC: u32 = DATA + 0x37000;
    const HITSRC_PATCH: u32 = 0x400;
    const OBJS: u32 = DATA + 0x39000;
    const OBJ_SIZE: u32 = 0x200;
    const BOOST: u32 = DATA + 0x3b000;

    /// `pos.z` of the probe, the distances of the hits from it, and the keys of the objects.
    const POS_ZS: [u32; 6] = [
        100.0f32.to_bits(),
        (-3.5f32).to_bits(),
        0,
        1e4f32.to_bits(),
        35184372088832.0f32.to_bits(),
        (-35184372088832.0f32).to_bits(),
    ];
    const DZ: [f32; 7] = [0.0, 1.0, -1.0, 2.0, -2.0, 0.5, 5.0];
    const KEYS: [u32; 6] = [0, 1, 2, 5, 0x8000_0000, 0xffff_ffff];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn get32(c: &mut Cpu, a: u32) -> u32 {
        c.bus.read32(a)
    }

    /// A 64-bit word in guest RAM (little endian).
    fn put64(c: &mut Cpu, at: u32, v: u64) {
        put32(c, at, v as u32);
        put32(c, at + 4, (v >> 32) as u32);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// Toggle the word at `at` between none and `alt`.
    fn toggle(c: &mut Cpu, at: u32, alt: u32) {
        let cur = get32(c, at);
        put32(c, at, if cur == 0 { alt } else { 0 });
    }

    fn root_cell(k: u32) -> u32 {
        NASH + ROOT_SIZE * k + ROOT_CELL
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn slot_of(n: u32) -> u32 {
        LOG + SLOT * (n % SLOTS)
    }

    /// Count the call and log the tag and the registers the callee takes (whole); the slot's
    /// address.
    fn enter(c: &mut Cpu, tag: u64, regs: &[usize]) -> u32 {
        let n = get32(c, COUNTER);
        put32(c, COUNTER, n + 1);
        let at = slot_of(n);
        put64(c, at, tag);
        for (i, &reg) in regs.iter().enumerate() {
            let v = c.g[reg][0];
            put64(c, at + REGS + 8 * i as u32, v);
        }
        at
    }

    /// Whether this call (already counted) is the scripted unwind: `pc` is set to the unwind
    /// address and the flag is raised.
    fn unwinds(c: &mut Cpu) -> bool {
        let n = get32(c, COUNTER).wrapping_sub(1);
        if n != get32(c, UNWIND_AT) {
            return false;
        }
        put32(c, UNWOUND, 1);
        c.pc = 0xdead_0000 | (n << 4);
        true
    }

    /// Return to the caller with a junk `v0` (the callees are void as far as the callers go).
    fn leave(c: &mut Cpu) {
        c.g[V0][0] = 0x5eed_0000_dead_beef;
        c.pc = c.g[RA][0] as u32;
    }

    /// The callee of patch `k`: the registers it takes and the eight words of the query. It adds the
    /// scripted number of hits (from `HITSRC`), through the query's own list, capacity and count
    /// pointer, and by the bits it changes the next root and `pos.z`.
    fn do_patch(c: &mut Cpu) {
        let at = enter(c, TAG_PATCH, &[A0, A1]);
        let (q, patch) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        for i in 0..8 {
            let w = get32(c, q.wrapping_add(4 * i));
            put32(c, at + EXTRA + 4 * i, w);
        }
        if unwinds(c) {
            return;
        }
        let k = (patch - PATCHES) / PATCH_SIZE;
        let mask = get32(c, MASK);
        let list = get32(c, q + 4);
        let cap = get32(c, q + 8);
        let count_at = get32(c, q + 0xc);
        let mut n = get32(c, count_at);
        for j in 0..get32(c, SCRIPT + 4 * k) {
            if n >= cap {
                break;
            }
            let src = HITSRC + HITSRC_PATCH * k + 0x80 * j;
            for w in 0..32 {
                let v = get32(c, src + 4 * w);
                put32(c, list + 0x80 * n + 4 * w, v);
            }
            n += 1;
        }
        put32(c, count_at, n);
        if mask & N_NODE != 0 && k < 7 {
            toggle(c, root_cell(k + 1), CELLS + CELL_SIZE * (k + 1));
        }
        if mask & N_POSZ != 0 {
            let z = get32(c, POS + POS_Z);
            put32(c, POS + POS_Z, z ^ 0x0040_0000);
        }
        leave(c);
    }

    /// `CollSegment_ctor(this, p0, p1, state)` with the parameter in `f12`: the registers it
    /// reads, `f12`, and the two vectors; by the bits it changes the hint and the first root's cell.
    fn do_segment(c: &mut Cpu) {
        let at = enter(c, TAG_SEGMENT, &[A0, A1, A2, A3]);
        let (a, b) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        let f12 = c.f[12];
        put32(c, at + EXTRA, f12);
        for i in 0..4 {
            let w = get32(c, a.wrapping_add(4 * i));
            put32(c, at + EXTRA + 4 + 4 * i, w);
            let w = get32(c, b.wrapping_add(4 * i));
            put32(c, at + EXTRA + 0x14 + 4 * i, w);
        }
        if unwinds(c) {
            return;
        }
        let mask = get32(c, MASK);
        if mask & N_HINT != 0 {
            let h = get32(c, NASH + GRID_HINT);
            put32(c, NASH + GRID_HINT, h ^ 0x0000_5a40);
        }
        if mask & N_NODE0 != 0 {
            toggle(c, root_cell(0), CELLS);
        }
        leave(c);
    }

    /// `WorldObj_dtor(this, flags)`: the registers it reads and the vtable word it finds.
    fn do_dtor(c: &mut Cpu) {
        let at = enter(c, TAG_DTOR, &[A0, A1]);
        let this = c.g[A0][0] as u32;
        let vtable = get32(c, this.wrapping_add(OBJECT_VTABLE));
        put32(c, at + EXTRA, vtable);
        if unwinds(c) {
            return;
        }
        leave(c);
    }

    macro_rules! gated_fakes {
        ($($name:ident $body:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body(c)
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        gate_patch do_patch s11 OVERRIDE_00335960 f_00335960__generated;
        gate_segment do_segment s11 OVERRIDE_0032E100 f_0032e100__generated;
        gate_dtor do_dtor s11 OVERRIDE_0034FBF0 f_0034fbf0__generated;
    }

    // --- The fixture. --------------------------------------------------------------------------

    /// The read-only range (`100000.0f`) of the old body.
    pub(crate) fn put_range(c: &mut Cpu) {
        put_words(c, GAME_GP - 0x2d5c, &[RANGE.0]);
    }

    /// What a test varies: the registers with random upper halves, the callbacks that may run
    /// (bits) and the callee unwinding at a call.
    #[derive(Clone, Copy)]
    struct Opts {
        wide: bool,
        mask: u32,
        unwind: bool,
    }

    const BASIC: Opts = Opts {
        wide: false,
        mask: 0,
        unwind: false,
    };

    /// A register for the value `v` whose upper half is not the sign extension (the old body
    /// addresses memory by the low word; the callees get the whole registers).
    fn reg(wide: bool, r: &mut Rng, v: u32) -> u64 {
        if wide {
            (((r.next_u32() | 1) as u64) << 32) | v as u64
        } else {
            sx(v)
        }
    }

    /// A register whose low word is `v` when it is only passed on: any 64-bit value when wide.
    fn any64(wide: bool, r: &mut Rng) -> u64 {
        if wide {
            ((r.next_u32() as u64) << 32) | r.next_u32() as u64
        } else {
            sx(r.next_u32())
        }
    }

    /// The machine every function starts from: scrambled registers, the fakes armed, the journal
    /// cleared, the bits and the unwind call chosen.
    fn begin(c: &mut Cpu, seed: u32, entry: u32, o: Opts, calls: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
        c.pc = entry;
        arm(c);
        put32(c, COUNTER, 0);
        put32(c, UNWOUND, 0);
        let at = r.next_u32() % calls;
        put32(c, UNWIND_AT, if o.unwind { at } else { u32::MAX });
        let bits = r.next_u32();
        put32(c, MASK, bits & o.mask);
        r
    }

    /// An object a hit points at (or none).
    fn hit_object(r: &mut Rng) -> u32 {
        if r.next_u32() % 3 == 0 {
            0
        } else {
            OBJS + OBJ_SIZE * (r.next_u32() % 4)
        }
    }

    /// The probe's machine: the eight roots (the cell of each present or not, the hint word), the
    /// position (usually in every root's column; `z` from a few values, and an edge float some of
    /// the time), the scripted hits of each patch (distances from `pos.z` of a few sizes so there
    /// are ties, the two objects of each present or not, keys from a few values), the range constant
    /// and the registers.
    fn nash_setup(c: &mut Cpu, seed: u32, o: Opts) {
        let mut r = begin(c, seed, PROBE_VERTICAL, o, 9);
        put_margins(c);
        put_range(c);

        let z = if r.next_u32() % 8 == 0 {
            r.edge_f32()
        } else {
            pick(&mut r, &POS_ZS)
        };
        for at in [POS, POS + 4] {
            let edge = r.edge_f32();
            let inside = 1000.0f32.to_bits();
            put32(c, at, pick(&mut r, &[inside, inside, inside, edge]));
        }
        put32(c, POS + POS_Z, z);
        fill(c, &mut r, OUTP, 4);
        fill(c, &mut r, OUTN, 4);

        fill(c, &mut r, NASH, 0x2a);
        let full = r.next_u32() % 3 == 0;
        for k in 0..8 {
            let (cell, patch) = (CELLS + CELL_SIZE * k, PATCHES + PATCH_SIZE * k);
            for (i, v) in [LEAF_LEVEL, 0, 0].into_iter().enumerate() {
                put32(c, NASH + ROOT_SIZE * k + 4 * i as u32, v);
            }
            let present = full || r.next_u32() % 4 != 0;
            put32(c, root_cell(k), if present { cell } else { 0 });
            put32(c, cell + CELL_PATCHES, patch);
        }

        let mut counts = [0u32; 8];
        match r.next_u32() % 8 {
            0 => {}
            1 => counts[r.next_u32() as usize % 8] = 1,
            2 => counts = [8; 8],
            _ => {
                for v in &mut counts {
                    *v = pick(&mut r, &[0, 0, 1, 2, 3]);
                }
            }
        }
        for (k, n) in counts.into_iter().enumerate() {
            put32(c, SCRIPT + 4 * k as u32, n);
            for j in 0..8 {
                let at = HITSRC + HITSRC_PATCH * k as u32 + 0x80 * j;
                fill(c, &mut r, at, 32);
                let dz = FpuF32::from_f32(DZ[r.next_u32() as usize % DZ.len()]);
                put32(c, at + HIT_Z, (FpuF32(z) + dz).0);
                let (a, b) = (hit_object(&mut r), hit_object(&mut r));
                put32(c, at + HIT_OBJECT_A, a);
                put32(c, at + HIT_OBJECT_B, b);
            }
        }
        fill(c, &mut r, OBJS, OBJ_SIZE);
        for m in 0..4 {
            let (a, b) = (pick(&mut r, &KEYS), pick(&mut r, &KEYS));
            put32(c, OBJS + OBJ_SIZE * m + OBJECT_A_KEY, a);
            put32(c, OBJS + OBJ_SIZE * m + OBJECT_B_KEY, b);
        }

        c.g[A0][0] = reg(o.wide, &mut r, NASH);
        c.g[A1][0] = reg(o.wide, &mut r, POS);
        c.g[A2][0] = reg(o.wide, &mut r, OUTP);
        c.g[A3][0] = reg(o.wide, &mut r, OUTN);
    }

    /// The object and flags of `Boost_v01`.
    fn boost_setup(c: &mut Cpu, seed: u32, o: Opts) {
        let mut r = begin(c, seed, BOOST_V01, o, 1);
        fill(c, &mut r, BOOST, 0x10);
        let flags = [0, 1, 3, 0x8000_0000, r.next_u32()];
        let flags = pick(&mut r, &flags);
        c.g[A0][0] = reg(o.wide, &mut r, BOOST);
        c.g[A1][0] = if o.wide {
            any64(true, &mut r)
        } else {
            sx(flags)
        };
    }

    /// The constructor's machine: `this` any 64-bit value (it is only handed back).
    fn ctor_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
        c.pc = CACHE_ENTRY_CTOR;
        c.g[A0][0] = match seed % 5 {
            0 => 0,
            1 => u64::MAX,
            2 => sx(DATA + 0x10 * (r.next_u32() & 0xfff)),
            3 => sx(r.next_u32()),
            _ => any64(true, &mut r),
        };
    }

    // The result goes to RAM (the oracle compares RAM, not registers): all of `v0`, when the
    // call came back.
    fn keep_result(c: &mut Cpu) {
        if get32(c, UNWOUND) == 0 {
            let v = c.g[V0][0];
            put64(c, RESULT, v);
        }
    }

    fn old_nash(c: &mut Cpu) {
        ssx3_ee::s11::f_003369d8__generated(c);
        keep_result(c);
    }

    fn new_nash(c: &mut Cpu) {
        a_nash_probe_vertical(c);
        keep_result(c);
    }

    fn old_ctor(c: &mut Cpu) {
        ssx3_ee::s11::f_00340970__generated(c);
        keep_result(c);
    }

    fn new_ctor(c: &mut Cpu) {
        a_ai_fwd_diff_cache_entry_ctor(c);
        keep_result(c);
    }

    /// The walk is Rust here: of the old one's calls only those of the patches and the segment count.
    fn no_walk(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] as u32 {
            COLLIDE_PATCH | SEGMENT_CTOR => fakes::kernel_map(c, call),
            _ => fakes::Map::Drop(0),
        }
    }

    fn run_nash(o: Opts) {
        fakes::boundary_mapped(
            old_nash,
            new_nash,
            SEEDS,
            &|c, seed| nash_setup(c, seed, o),
            no_walk,
            &[walk_frames()],
        );
    }

    fn run_boost(o: Opts) {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_003415a8__generated,
            a_boost_v01,
            SEEDS,
            &|c, seed| boost_setup(c, seed, o),
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: the point outside the cell on x (below or above, y never read) or on y (inside
    // on x; below or above): no call; a point inside: the instance list of the node (none to
    // three items), then the object list, each item called with `q` and the item; a leaf cell
    // (level 11) stops there; otherwise the sub-cell buffer written (`level - 1` and the doubled
    // coordinates, the cell's levels and coordinates strange: the scale from the level's bits
    // overflowing, negative, zero; the doubling and the `+1` wrapping; big integers rounding in
    // `cvt.s.w`), the first child, then the seven others in the Gray-code order (the buffer word
    // stepped before the slot is looked at: a null child still moves it), each with the four
    // registers whole and the buffer address in `t1`. The calls compare through the fakes' log
    // (every register the callee takes, the four buffer words, the eight query words) and
    // `f12`/`f13` through the oracle's call log (the machine scrambles them and the walk never
    // sets them).
    // Branches: `a0..a3`, `t0` and `t1` with random upper halves (the cell, the point pointer
    // and the node addressed by their low words; `flag`, `q`, `q2` and `ctx` forwarded whole to
    // the recursion, `q` to the item callees).
    // Branches: the callees changing what the old body reads again: the `next` of the item it
    // just called, the head of the object list (read after the instance loop), the cell's level
    // (read again after both lists: a leaf now, or not), its coordinates, the first child slot
    // (all three read after the lists), a word of the sub-cell buffer (read back before each
    // step) and the next child slot (read right before it is used), in random combinations.
    // Branches: the callee that unwinds at call 0 to 13 (an item callee or a recursion): nothing
    // after it runs, the RAM written before stays and the frame is given back.
    // Everything at once.
    // The fixture reaches what the tests above claim: over the seeds of the basic fixture the
    // point is below, inside and above on x, and (inside on x) on y; a point outside makes no
    // call and one inside calls the item callees and, below the leaf level, all eight octants
    // in the visiting order (the sub-cell is the doubled cell plus the octant, the level one
    // lower, `t1` the frame buffer under the walk's, `a1` and `a3` the walk's own).
    // Branches: each of the eight roots with and without a cell; the position in the column or not;
    // the segment made over the two vectors (x, y of the position, `pos.z` minus and plus the range,
    // 1.0) with the parameter in `f12` (about a half, or 1.0 where the range rounds away; the
    // clamp's other branches follow the same code); hits of 0 to 8 per patch (none, one, 64 in all)
    // and the answer: none (false), one (copied) or the nearest to `pos.z` with the ties by the keys
    // of the two objects (each hit with or without an object A, B; keys equal, lower, higher and
    // wrapped); the two quadwords copied to the outputs.
    #[test]
    fn nash_probe_vertical_boundary() {
        run_nash(BASIC);
    }

    // Branches: the hash, the position and the outputs with random upper halves (addressed by the
    // low words).
    #[test]
    fn nash_probe_vertical_wide_boundary() {
        run_nash(Opts {
            wide: true,
            ..BASIC
        });
    }

    // Branches: the callees changing what the old body reads again: the hint and the first root's
    // cell (after the segment), the next root's cell (after each call) and `pos.z` (read again when
    // the hits are weighed, so the nearest hit moves).
    #[test]
    fn nash_probe_vertical_callbacks_boundary() {
        run_nash(Opts {
            mask: N_ALL,
            ..BASIC
        });
    }

    // Branches: the callee that unwinds at the segment (call 0) or at a patch (1 to 8):
    // nothing after it runs, the RAM written before stays and the frame is given back.
    #[test]
    fn nash_probe_vertical_unwind_boundary() {
        run_nash(Opts {
            mask: N_ALL,
            unwind: true,
            ..BASIC
        });
    }

    // Everything at once.
    #[test]
    fn nash_probe_vertical_mixed_boundary() {
        run_nash(Opts {
            wide: true,
            mask: N_ALL,
            unwind: true,
        });
    }

    // The fixture reaches what the tests above claim: the answer is both false and true, the
    // hit count is 0, 1 and more, ties are decided by each of the four key paths, every patch is
    // collided, and the segment's parameter is both 1.0 and not.
    #[test]
    fn nash_probe_vertical_fixture_reaches_branches() {
        let mut answers = [0u32; 2];
        let mut counts = [0u32; 3];
        let mut paths = [false; 4];
        let mut cells = [false; 8];
        let (mut one, mut other) = (0u32, 0u32);
        for seed in 0..SEEDS {
            let mut c = crate::difftest::fresh();
            nash_setup(&mut c, seed, BASIC);
            let top = c.g[SP][0] as u32;
            a_nash_probe_vertical(&mut c);
            let hit = (c.g[V0][0] & 1) as usize;
            answers[hit] += 1;
            let calls = get32(&mut c, COUNTER);
            assert!(calls <= 9, "{calls} calls");
            let f12 = get32(&mut c, slot_of(0) + EXTRA);
            if f12 == FpuF32::ONE.0 {
                one += 1;
            } else {
                other += 1;
            }
            let frame = top - NASH_FRAME;
            for k in 1..calls {
                let patch = get32(&mut c, slot_of(k) + REGS + 8);
                cells[((patch - PATCHES) / PATCH_SIZE) as usize] = true;
            }
            let count = get32(&mut c, frame + HIT_COUNT);
            counts[(count as usize).min(2)] += 1;
            assert_eq!(hit == 1, count > 0, "seed {seed}");
            if count == 0 {
                continue;
            }
            let z = FpuF32(get32(&mut c, POS + POS_Z));
            let at = |i: u32| frame + HITS + (i << HIT_SIZE_SHIFT);
            let mut best = 0;
            let mut best_diff = (FpuF32(get32(&mut c, at(0) + HIT_Z)) - z).abs();
            for i in 1..count {
                let diff = (FpuF32(get32(&mut c, at(i) + HIT_Z)) - z).abs();
                if diff.lt(best_diff) {
                    best_diff = diff;
                    best = i;
                } else if diff.eq_s(best_diff) {
                    let cand_a = get32(&mut c, at(i) + HIT_OBJECT_A) != 0;
                    let best_a = get32(&mut c, at(best) + HIT_OBJECT_A) != 0;
                    paths[2 * cand_a as usize + best_a as usize] = true;
                    if prefers(&mut c, at(i), at(best)) {
                        best = i;
                    }
                }
            }
            for w in 0..4 {
                let (p, n) = (
                    get32(&mut c, at(best) + 4 * w),
                    get32(&mut c, at(best) + HIT_NORMAL + 4 * w),
                );
                assert_eq!(get32(&mut c, OUTP + 4 * w), p, "seed {seed} p{w}");
                assert_eq!(get32(&mut c, OUTN + 4 * w), n, "seed {seed} n{w}");
            }
        }
        assert!(answers.iter().all(|&n| n > 0), "answers {answers:?}");
        assert!(counts.iter().all(|&n| n > 0), "counts {counts:?}");
        assert!(paths.iter().all(|&p| p), "paths {paths:?}");
        assert!(cells.iter().all(|&p| p), "cells {cells:?}");
        assert!(one > 0 && other > 0, "f12 {one} {other}");
    }

    // Branches: `this` (any 64-bit value, a pointer or not) comes back whole, and nothing is
    // written (the loops over the member arrays are empty).
    #[test]
    fn ai_fwd_diff_cache_entry_ctor_boundary() {
        fakes::boundary_mapped(
            old_ctor,
            new_ctor,
            SEEDS,
            &|c, seed| ctor_setup(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: the vtable word written (the old value random), then the destructor called with
    // `this` and `flags` (0, 1, 3, the top bit and random) in the registers, whole; the
    // destructor reads the vtable back through `this`, so the store happens before the call.
    #[test]
    fn boost_v01_boundary() {
        run_boost(BASIC);
    }

    // Branches: `this` and `flags` with random upper halves (the vtable at the low word of
    // `this`, both registers whole to the destructor).
    #[test]
    fn boost_v01_wide_boundary() {
        run_boost(Opts {
            wide: true,
            ..BASIC
        });
    }

    // Branches: the destructor unwinds (call 0): the vtable store stays and the call ends.
    #[test]
    fn boost_v01_unwind_boundary() {
        run_boost(Opts {
            unwind: true,
            ..BASIC
        });
    }
}
