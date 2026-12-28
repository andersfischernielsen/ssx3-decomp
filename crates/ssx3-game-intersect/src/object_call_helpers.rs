//! `object_call_helpers`: native follow-ups of two functions the intersection and object boundaries
//! studied for ABI proofs (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-call-helpers`; typed state: area `ob`, list O3-4): `SplineModifier_EvalPathAtDistance`
//! (0x345248, the path cursor's `getPos(t, pos, vel, acc)`) and `WorldObj_GetMatrices` (0x360998,
//! slot 27 of the plain instance node).
//!
//! `SplineModifier_EvalPathAtDistance` wraps `t` into the path (`t - floor(t / length) * length`:
//! `cvt.w.s` truncates, one is taken off when the quotient was negative and not whole), walks the
//! cursor's key chain backwards while `t < key.t0` and the key has a predecessor, then forwards
//! while the next key starts at or before `t` ([`walk_path`]), and evaluates the key's cubic
//! segment at the wrapped `t` with the segment entry (`object_spline_segment`, a direct call: it
//! writes the three out pointers, typed parts through the parts). The typed callers use the value
//! form instead (`object_spline_segment::spline_eval_segment`), which shares the walk.
//!
//! The cursor is the typed [`SplineCursor`] (`cSpline`, at a spline modifier's `+0xd8` and a
//! multi-spline modifier's `+0x48`; the modifiers' constructors adopt it). The walk reads and
//! writes it through `read_cursor`/`with_cursor`: typed when it is live, its guest words
//! otherwise; it never adopts. The key records (`+0x60` previous, `+0x64` next, `+0x84` start)
//! are level data in guest RAM. The float arithmetic goes through `FpuF32` (truncating, no NaN,
//! denormals flushed): the wrapped `t` reaches the segment and guest memory.
//!
//! `WorldObj_GetMatrices` is a leaf answering null: a plain world object has no animation matrices.
//!
//! Not reproduced on purpose: cycle charges, the 0x10 frame the old body spills `ra` into, the
//! dispatcher's two re-entry heads (0x345298, 0x3452d8) and the event check at the walk loops'
//! back edges (native code has no time to deliver an event in), the cursor's index and key stored
//! at every step (the typed walk stores them once, when they changed), the call of the segment
//! through the function table (a direct call), the stale leftovers (`v0`, `v1`, `at`, `t0` =
//! `this`, `f0`..`f2`, `f12`, the FPU condition bit) the old body leaves behind a void function.
//! Added: a walk of more than `MAX_KEY_STEPS` keys (a corrupt, cyclic chain: the old body would
//! spin in it forever) halts with a message instead of hanging the machine.

use crate::abi::{arg, farg, ret, set_ret};
use crate::call::Unwound;
use crate::object_spline_segment::spline_modifier_eval_segment;
use crate::ps2f::FpuF32;
pub use crate::transform_modifiers::SplineCursor;
use crate::transform_modifiers::{read_cursor, with_cursor};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest layouts. ----------------------------------------------------------------------------

ssx3_ee_rt::guest_struct! {
    /// The cursor's earlier type, kept only for the users in `ssx3-game-object` that have not
    /// switched to [`SplineCursor`] yet (`spline3d.rs`, `debouncenode_2.rs`, `debouncenode_3.rs`,
    /// `multiparticle_2.rs`, `splinemodifier*.rs`). The same words; the names map `id` ->
    /// `spline_id`, `index` -> `seg_index` (an `i32`), `key` -> `seg`. Objects are keyed by
    /// type: a `PathFollower` read of a live [`SplineCursor`] reads its stale block (and the other
    /// way round, which [`cursor_words`] bridges), so every user switches before the modifiers'
    /// constructors adopt the cursor; then this type, [`make_follower_live`] and the bridge go.
    pub struct PathFollower: 0x10 {
        0x0 =>
            /// The path: its level section in the low byte, its number there above it (-1: none).
            pub id: u32,
        0x4 =>
            /// The current key: how many keys it is from the path's first one, and its address.
            pub index: u32,
        0x8 => pub key: u32,
        0xc =>
            /// The path's length.
            pub length: f32,
    }
}

impl PathFollower {
    /// No path yet.
    pub fn reset(&mut self) {
        self.id = u32::MAX;
        self.index = 0;
        self.key = 0;
        self.length = 0.0;
    }

    /// The path's length for PS2 arithmetic.
    pub fn length(&self) -> FpuF32 {
        FpuF32::from_f32(self.length)
    }
}

/// Tests of the users of [`PathFollower`]: a live follower at `addr` with the words the block
/// holds now; the block then holds the inverse of each.
pub fn make_follower_live(c: &mut Cpu, addr: u32) {
    c.object::<PathFollower>(addr);
    for at in (addr..addr + PathFollower::SIZE).step_by(4) {
        let word = c.bus.read32(at);
        c.bus.write32(at, !word);
    }
}

impl SplineCursor {
    /// No path yet.
    pub fn reset(&mut self) {
        self.spline_id = u32::MAX;
        self.seg_index = 0;
        self.seg = 0;
        self.length = 0.0;
    }

    /// The path's length for PS2 arithmetic.
    pub fn length(&self) -> FpuF32 {
        FpuF32::from_f32(self.length)
    }
}

/// Tests: a live cursor at `addr` with the words the block holds now; the block then holds the
/// inverse of each, so a reader of the block instead of the object sees four wrong words.
pub fn make_cursor_live(c: &mut Cpu, addr: u32) {
    c.object::<SplineCursor>(addr);
    for at in (addr..addr + SplineCursor::SIZE).step_by(4) {
        let word = c.bus.read32(at);
        c.bus.write32(at, !word);
    }
}

/// A key of the chain: its predecessor, its successor (null at the ends) and the path position
/// it starts at (a float).
const KEY_PREV: u32 = 0x60;
const KEY_NEXT: u32 = 0x64;
const KEY_T0: u32 = 0x84;

/// More keys than any path has: a walk this long is a cyclic chain.
const MAX_KEY_STEPS: u32 = 1 << 20;

// --- Helpers. ----------------------------------------------------------------------------------

/// A pointer word of the level data (`lw`, the low word).
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// A float word as `lwc1` loads it.
fn rd_f32(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

/// Stop the machine with a diagnostic; the caller returns the `Unwound` this gives.
fn halt(c: &mut Cpu, msg: &str) -> Unwound {
    let pc = c.pc;
    c.fatal(pc, msg);
    Unwound
}

/// Count one step of a chain walk; a walk that never ends halts.
fn count_step(c: &mut Cpu, steps: &mut u32) -> R<()> {
    *steps += 1;
    if *steps > MAX_KEY_STEPS {
        return Err(halt(
            c,
            "SplineModifier_EvalPathAtDistance: the key chain does not end",
        ));
    }
    Ok(())
}

// --- The walk. ---------------------------------------------------------------------------------

/// `cSpline::getPos`'s walk: `t` wrapped into the path length (the quotient truncated toward
/// zero, one less when that rounded up), the key chain walked from the cursor's current key
/// (back while `t < key.t0` and a previous key exists, then forward while the next key's start
/// is at or below `t`), the cursor's index and key written when they changed. Answers the
/// wrapped `t` and the key; `Unwound` when the chain never ends (halt).
pub(crate) fn walk_path(c: &mut Cpu, cursor: u32, t: FpuF32) -> R<(FpuF32, u32)> {
    let (length, index, key) = cursor_words(c, cursor);
    let start = (index, key);
    let quotient = t.div(length);
    let mut whole = FpuF32::from_i32(quotient.to_i32());
    if quotient.lt(whole) {
        whole = whole - FpuF32::ONE;
    }
    let t = t - whole * length;

    let (mut index, mut key) = start;
    let mut steps = 0;
    while t.lt(rd_f32(c, key.wrapping_add(KEY_T0))) {
        let previous = rd32(c, key.wrapping_add(KEY_PREV));
        if previous == 0 {
            break;
        }
        count_step(c, &mut steps)?;
        (index, key) = (index.wrapping_sub(1), previous);
    }
    let mut steps = 0;
    loop {
        let next = rd32(c, key.wrapping_add(KEY_NEXT));
        if next == 0 || !rd_f32(c, next.wrapping_add(KEY_T0)).le(t) {
            break;
        }
        count_step(c, &mut steps)?;
        (index, key) = (index.wrapping_add(1), next);
    }
    if (index, key) != start {
        set_cursor_key(c, cursor, index, key);
    }
    Ok((t, key))
}

/// The cursor's length, key index and key: through a live [`PathFollower`] while one lives there
/// (the earlier type: some tests of `ssx3-game-object` still make one live, until list W3-3
/// switches them and deletes it, with this branch), else [`read_cursor`] (typed or guest words).
pub(crate) fn cursor_words(c: &mut Cpu, at: u32) -> (FpuF32, i32, u32) {
    if c.live_object::<PathFollower>(at).is_some() {
        return c.read_object(at, |f: &PathFollower| (f.length(), f.index as i32, f.key));
    }
    read_cursor(c, at, |k| (k.length(), k.seg_index, k.seg))
}

/// The cursor's current key (as [`cursor_words`]: a live [`PathFollower`] first).
fn set_cursor_key(c: &mut Cpu, at: u32, index: i32, key: u32) {
    if c.live_object::<PathFollower>(at).is_some() {
        c.with_view(at, |f: &mut PathFollower| {
            (f.index, f.key) = (index as u32, key)
        });
    } else {
        with_cursor(c, at, |k| (k.seg_index, k.seg) = (index, key));
    }
}

// --- SplineModifier_EvalPathAtDistance. --------------------------------------------------------

/// `void SplineModifier_EvalPathAtDistance(cSpline* this, float t, sDebVec4* pos, sDebVec4* vel,
/// sDebVec4* acc)` (0x345248): the cursor's walk to the key that holds `t` ([`walk_path`]) and
/// that key's segment at the wrapped `t` stored through `pos`, `vel` and `acc` (the segment entry:
/// a pointer into a live part's path vectors is stored through the part). Returns `Unwound` when
/// the chain never ends (halt; nothing is stored).
pub fn spline_modifier_eval_path_at_distance(
    c: &mut Cpu,
    this: u32,
    t: FpuF32,
    pos: u32,
    vel: u32,
    acc: u32,
) -> R<()> {
    // VF3's upper lanes in the segment: `a0`'s upper doubleword, which the old call left as the
    // caller had it.
    let a0_hi = c.g[A0][1];
    let (t, key) = walk_path(c, this, t)?;
    spline_modifier_eval_segment(c, key, t, pos, vel, acc, a0_hi);
    Ok(())
}

// --- WorldObj_GetMatrices. ---------------------------------------------------------------------

/// `Matrix* cWorldObj::getAnimMats()` (0x360998, slot 27): a plain world object has no animation
/// matrices: null.
pub fn world_obj_get_matrices() -> u32 {
    0
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_spline_modifier_eval_path_at_distance(c: &mut Cpu) {
    let this = arg(c, 0);
    let t = farg(c, 0);
    let (pos, vel, acc) = (arg(c, 1), arg(c, 2), arg(c, 3));
    if spline_modifier_eval_path_at_distance(c, this, t, pos, vel, acc).is_ok() {
        ret(c);
    }
}

fn a_world_obj_get_matrices(c: &mut Cpu) {
    set_ret(c, world_obj_get_matrices());
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_5248,
        a_spline_modifier_eval_path_at_distance,
        "SplineModifier_EvalPathAtDistance",
    ),
    (
        0x0036_0998,
        a_world_obj_get_matrices,
        "WorldObj_GetMatrices",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map};
    use crate::difftest::{DATA, Rng, adopt_stale, fill, fresh};
    use crate::transform_modifiers::{MultiNodePath, SplineModifier};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 300;
    /// This list's magic (it salts the fixtures; nothing is faked).
    const MAGIC: u32 = 0x5e0a_003e;
    /// `SplineModifier_EvalSegment(key, t, pos, vel, acc)`, the segment entry the old body calls
    /// by address (the typed body calls it directly).
    const EVAL_SEGMENT: u32 = 0x0034_5048;

    // Scratch (all inside `DATA + 0x10000..0x40000`): the outcome the wrappers store, the
    // cursor, the output buffers, a spline modifier (0xf0 block) and a multi node whose path
    // vectors are the outputs of some seeds, and the key chain.
    const RESULT: u32 = DATA + 0x1_0100;
    const TRACK: u32 = DATA + 0x1_4000;
    const OUT: u32 = DATA + 0x1_8000;
    const SMOD: u32 = DATA + 0x1_9000;
    const NODE: u32 = DATA + 0x1_9200;
    const KEYS: u32 = DATA + 0x2_0000;
    const KEY_COUNT: u32 = 6;

    /// The path lengths of the fixtures (two negative ones).
    const LENGTHS: [f32; 7] = [1.0, 2.0, 3.5, 0.25, 10.0, -1.0, -3.5];

    fn key_at(i: u32) -> u32 {
        KEYS + 0x100 * i
    }

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    /// A pointer register for the low word `v`: sign-extended, one time in three with a random
    /// upper half (the body uses the low word only).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 3 {
            0 => ((r.next_u32() as u64) << 32) | v as u64,
            _ => sx(v),
        }
    }

    // The segment entry runs for real on the old side (its stores are compared in RAM); the
    // typed side calls it directly, so its record is dropped.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == EVAL_SEGMENT {
            Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    /// What a fixture decided (read by the coverage test).
    struct Scene {
        mode: u32,
        place: u32,
    }

    // A cursor lives inside its modifier: the block that is freed takes it along with its words
    // written back, the block that comes next at the address finds none, and the modifier's words
    // around it stay. Both modifiers: the size of the block and the cursor's place in it.
    #[test]
    fn a_cursor_goes_with_its_modifier() {
        for (size, at) in [(0xf0, 0xd8), (0x58, 0x48)] {
            let mut c = fresh();
            let (block, cursor) = (TRACK, TRACK + at);
            c.note_block(block, size);
            for off in (0..size).step_by(4) {
                put32(&mut c, block + off, 0x5e00_0000 | off);
            }
            c.object::<SplineCursor>(cursor).seg_index = 7;
            c.free_block(block);
            assert!(c.live_object::<SplineCursor>(cursor).is_none());
            for off in (0..size).step_by(4) {
                let want = if off == at + 4 { 7 } else { 0x5e00_0000 | off };
                assert_eq!(c.bus.read32(block + off), want, "{size:#x}: word {off:#x}");
            }

            c.note_block(block, size);
            c.object::<SplineCursor>(cursor).seg_index = 8;
            c.note_block(block, size);
            assert!(c.live_object::<SplineCursor>(cursor).is_none());
            assert_eq!(c.bus.read32(cursor + 4), 7, "{size:#x}: a stale word");
        }
    }

    // The walk never adopts the cursor (only the modifiers' constructors do): a step writes its
    // guest words when it is not live, the live object when it is.
    #[test]
    fn the_walk_never_adopts_the_cursor() {
        for (t, steps, live) in [
            (0.5f32, false, false),
            (1.5, true, false),
            (1.5, true, true),
        ] {
            let mut c = fresh();
            fakes::machine(&mut c, 0, MAGIC as u64, 0);
            let (first, second) = (key_at(0), key_at(1));
            put32(&mut c, first + KEY_PREV, 0);
            put32(&mut c, first + KEY_NEXT, second);
            put32(&mut c, first + KEY_T0, 0);
            put32(&mut c, second + KEY_NEXT, 0);
            put32(&mut c, second + KEY_T0, 1.0f32.to_bits());
            put32(&mut c, TRACK + 0x4, 0);
            put32(&mut c, TRACK + 0x8, first);
            put32(&mut c, TRACK + 0xc, 10.0f32.to_bits());
            if live {
                make_cursor_live(&mut c, TRACK);
            }
            let t = FpuF32::from_f32(t);
            let (_, key) = walk_path(&mut c, TRACK, t).expect("a chain that ends");
            assert_eq!(key, if steps { second } else { first });
            assert_eq!(c.live_object::<SplineCursor>(TRACK).is_some(), live);
            let (index, seg) = read_cursor(&mut c, TRACK, |k| (k.seg_index, k.seg));
            assert_eq!((index, seg), (steps as i32, key));
            if !live {
                assert_eq!(c.bus.read32(TRACK + 0x8), key);
            }
        }
    }

    #[test]
    fn spline_cursor_layout() {
        SplineCursor::check_layout();
        PathFollower::check_layout();
    }

    // A scrambled machine at 0x345248. `seed % 7` picks the scene:
    //   0, 1, 2, 4  a regular chain (the six keys start at `L * (i + 1) / 7`, so a wrapped `t`
    //               lands before the first key, between two keys or after the last) and `t`
    //               anywhere in `L * [-1.5, 3.5)`: the quotient truncated down (positive `t`),
    //               up and corrected (negative `t` with a positive length; with a negative
    //               length the other way round);
    //   3           the same chain and `t` a whole multiple of the length (nothing to correct);
    //   5           a chain of random edge floats (denormals, zeros, equal starts, signs, the
    //               largest exponent), a random length and a random `t`;
    //   6           `t` exactly the start of one key (the back test `t < t0` fails, the forward
    //               test `t0 <= t` holds: the walk steps over equal starts);
    // The cursor starts at a random key with a random index (wrapping values among them); half of
    // the time it is a live object whose block then holds other words. `(seed / 7) % 3` picks
    // the outputs: three buffers, the path vectors of a live spline modifier (`+0xa0`, `+0xb0`,
    // `+0xc0`), or those of a live multi node (`+0x00`, `+0x10`, `+0x20`); the live parts are
    // adopted after every raw write, their block bytes inverted.
    fn setup(c: &mut Cpu, seed: u32) -> Scene {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0034_5248, 0);
        c.pc = 0x0034_5248;
        let mode = seed % 7;
        let place = (seed / 7) % 3;
        let l = pick(&mut r, &LENGTHS);
        for i in 0..KEY_COUNT {
            let key = key_at(i);
            for w in 0..0x40 {
                let v = r.edge_f32();
                put32(c, key + 4 * w, v);
            }
            let prev = if i == 0 { 0 } else { key_at(i - 1) };
            let next = if i + 1 == KEY_COUNT { 0 } else { key_at(i + 1) };
            put32(c, key + KEY_PREV, prev);
            put32(c, key + KEY_NEXT, next);
            let t0 = if mode == 5 {
                r.edge_f32()
            } else {
                (l * ((i + 1) as f32) / ((KEY_COUNT + 1) as f32)).to_bits()
            };
            put32(c, key + KEY_T0, t0);
        }
        let start = r.next_u32() % KEY_COUNT;
        let index = match r.next_u32() % 8 {
            0 => 0,
            1 => 1,
            2 => 0xffff_ffff,
            3 => 0x7fff_ffff,
            4 => 0x8000_0000,
            _ => r.next_u32(),
        };
        let length = if mode == 5 { r.edge_f32() } else { l.to_bits() };
        for w in 0..4 {
            let v = r.next_u32();
            put32(c, TRACK + 4 * w, v);
        }
        put32(c, TRACK + 0x4, index);
        put32(c, TRACK + 0x8, key_at(start));
        put32(c, TRACK + 0xc, length);
        fill(c, &mut r, OUT, 0x30 / 4);
        fill(c, &mut r, SMOD, 0xf0 / 4);
        fill(c, &mut r, NODE, 0x60 / 4);
        let live_cursor = r.next_u32() % 2 == 0;
        let t = match mode {
            5 => r.edge_f32(),
            6 => c.bus.read32(key_at(r.next_u32() % KEY_COUNT) + KEY_T0),
            3 => (l * ((r.next_u32() % 7) as f32 - 3.0)).to_bits(),
            _ => {
                let u = r.next_u32() as f32 / u32::MAX as f32 * 5.0 - 1.5;
                (l * u).to_bits()
            }
        };
        let outs = match place {
            1 => [SMOD + 0xa0, SMOD + 0xb0, SMOD + 0xc0],
            2 => [NODE, NODE + 0x10, NODE + 0x20],
            _ => [OUT, OUT + 0x10, OUT + 0x20],
        };
        c.g[A0][0] = junk(&mut r, TRACK);
        c.g[A1][0] = junk(&mut r, outs[0]);
        c.g[A2][0] = junk(&mut r, outs[1]);
        c.g[A3][0] = junk(&mut r, outs[2]);
        c.f[12] = t;
        if live_cursor {
            make_cursor_live(c, TRACK);
        }
        match place {
            1 => adopt_stale::<SplineModifier>(c, SMOD),
            2 => adopt_stale::<MultiNodePath>(c, NODE),
            _ => {}
        }
        Scene { mode, place }
    }

    // The wrappers store the outcome the oracle compares (it compares RAM, not registers): where
    // the function went, and the stack and return registers once it returned.
    fn outcome(c: &mut Cpu, ra: u64) {
        let (pc, sp, ra_now) = (c.pc, c.g[SP][0], c.g[RA][0]);
        c.bus.write64(RESULT, pc as u64);
        if pc == ra as u32 {
            c.bus.write64(RESULT + 8, sp);
            c.bus.write64(RESULT + 0x10, ra_now);
        }
    }

    fn old_eval_path(c: &mut Cpu) {
        let ra = c.g[RA][0];
        ssx3_ee::s11::f_00345248__generated(c);
        outcome(c, ra);
    }

    fn typed_eval_path(c: &mut Cpu) {
        let ra = c.g[RA][0];
        a_spline_modifier_eval_path_at_distance(c);
        outcome(c, ra);
    }

    // Branches (see `setup` for the scenes, `..._fixture_reaches_the_branches` for the check that
    // each is taken): the wrap with the quotient already whole, truncated down and corrected (`q <
    // trunc(q)`), with a negative length and with a zero, denormal or huge one (mode 5); the back
    // walk not taken (`t >= t0`), one step, several, and stopped by the first key having no
    // predecessor; the forward walk not taken (the next start above `t`, or no next key), several
    // steps, stopped by a start above `t` and by the last key; equal starts; the cursor's index
    // and key after the walk (wrapping indexes; a live cursor or its guest words); the segment of
    // the key after the walk at the wrapped `t`, stored into buffers or into a live part's path
    // vectors (the old side runs the real segment entry, compared in RAM).
    #[test]
    fn spline_modifier_eval_path_at_distance_boundary() {
        fakes::boundary_mapped(
            old_eval_path,
            typed_eval_path,
            SEEDS,
            &|c, seed| {
                setup(c, seed);
            },
            map,
            &[],
        );
    }

    // The fixtures take every branch the boundary test claims (the cursor's final key says
    // which walks happened; the wrapped `t` says why they stopped).
    #[test]
    fn spline_modifier_eval_path_at_distance_fixture_reaches_the_branches() {
        #[derive(Default)]
        struct Seen {
            back: bool,
            back_far: bool,
            forward: bool,
            forward_far: bool,
            stay: bool,
            first_end: bool,
            last_end: bool,
            forward_compare: bool,
            negative_fraction: bool,
            places: [bool; 3],
        }
        let position = |key: u32| (key - KEYS) / 0x100;
        let mut seen = Seen::default();
        for seed in 0..SEEDS {
            let mut c = fresh();
            let scene = setup(&mut c, seed);
            let (key, length) = read_cursor(&mut c, TRACK, |k| (k.seg, k.length));
            let before = position(key);
            let t = f32::from_bits(c.f[12]);
            let first_t0 = f32::from_bits(c.bus.read32(key_at(0) + KEY_T0));
            let (wrapped, after) = walk_path(&mut c, TRACK, FpuF32(t.to_bits())).expect("ends");
            let after = position(after);
            let regular = scene.mode != 5;
            seen.back |= after < before;
            seen.back_far |= after + 2 <= before;
            seen.forward |= after > before;
            seen.forward_far |= after >= before + 2;
            seen.stay |= after == before;
            seen.last_end |= after == KEY_COUNT - 1;
            seen.forward_compare |= after > before && after < KEY_COUNT - 1;
            seen.negative_fraction |=
                regular && t != 0.0 && (t < 0.0) != (length < 0.0) && (t / length).fract() != 0.0;
            seen.first_end |= regular && after == 0 && wrapped.to_f32() < first_t0;
            seen.places[scene.place as usize] = true;
        }
        assert!(seen.back, "no back walk");
        assert!(seen.back_far, "no back walk of several keys");
        assert!(seen.forward, "no forward walk");
        assert!(seen.forward_far, "no forward walk of several keys");
        assert!(seen.stay, "no seed that leaves the key");
        assert!(seen.first_end, "no back walk stopped by the first key");
        assert!(seen.last_end, "no forward walk stopped by the last key");
        assert!(seen.forward_compare, "no forward walk stopped by a start");
        assert!(
            seen.negative_fraction,
            "no wrap with the quotient rounded up"
        );
        assert_eq!(seen.places, [true; 3], "output placements");
    }

    // A cyclic key chain (a key that is its own predecessor, or its own successor) would keep the
    // old body in its walk forever, so there is nothing to compare it with: the typed body halts
    // before the segment. Typed only: the fatal hook marks the machine (the standard idiom). The
    // test checks the halt and that nothing was stored: the steps walked before it are not
    // stored in the cursor (the old body stored each one).
    #[test]
    fn spline_modifier_eval_path_at_distance_cyclic_chain_halts() {
        const MARK: u32 = 0xdead_0b1d;
        const UNTOUCHED: u32 = 0x5e5e_5e5e;
        // (the key's start, `t`): `t` below the start walks back, above it walks forward.
        for (forward, t0, t) in [(false, 1.0f32, 0.5f32), (true, 0.25, 0.5)] {
            let mut c = fresh();
            fakes::machine(&mut c, forward as u32, MAGIC as u64 ^ 0x0034_5249, 0);
            c.hooks.fatal = |c, _, _| c.cop0[0] = MARK;
            c.cop0[0] = 0;
            let key = key_at(0);
            put32(&mut c, key + KEY_PREV, key);
            put32(&mut c, key + KEY_NEXT, key);
            put32(&mut c, key + KEY_T0, t0.to_bits());
            put32(&mut c, TRACK + 0x4, 7);
            put32(&mut c, TRACK + 0x8, key);
            put32(&mut c, TRACK + 0xc, 10.0f32.to_bits());
            for w in 0..12 {
                put32(&mut c, OUT + 4 * w, UNTOUCHED);
            }
            let result = spline_modifier_eval_path_at_distance(
                &mut c,
                TRACK,
                FpuF32::from_f32(t),
                OUT,
                OUT + 0x10,
                OUT + 0x20,
            );
            assert!(result.is_err(), "forward {forward}: the walk must halt");
            assert_eq!(c.cop0[0], MARK, "forward {forward}: the fatal hook ran");
            for w in 0..12 {
                assert_eq!(
                    c.bus.read32(OUT + 4 * w),
                    UNTOUCHED,
                    "forward {forward}: a store"
                );
            }
            assert_eq!(c.bus.read32(TRACK + 0x4), 7, "forward {forward}: the index");
        }
    }

    // The leaf: `v0` whole zero, the argument registers and the stack left alone, back to `ra`.
    fn leaf_outcome(c: &mut Cpu) {
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT + 8, c.pc as u64);
        c.bus.write64(RESULT + 0x10, c.g[SP][0]);
        c.bus.write64(RESULT + 0x18, c.g[RA][0]);
        for (i, reg) in [A0, A1, A2, A3].into_iter().enumerate() {
            c.bus.write64(RESULT + 0x20 + 8 * i as u32, c.g[reg][0]);
        }
    }

    fn old_get_matrices(c: &mut Cpu) {
        ssx3_ee::s12::f_00360998__generated(c);
        leaf_outcome(c);
    }

    fn typed_get_matrices(c: &mut Cpu) {
        a_world_obj_get_matrices(c);
        leaf_outcome(c);
    }

    // Straight-line leaf (no branch): answers a whole zero whatever `v0` and the arguments hold.
    #[test]
    fn world_obj_get_matrices_boundary() {
        fakes::boundary_mapped(
            old_get_matrices,
            typed_get_matrices,
            64,
            &|c, seed| {
                fakes::machine(c, seed, MAGIC as u64 ^ 0x0036_0998, 0);
                c.pc = 0x0036_0998;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
