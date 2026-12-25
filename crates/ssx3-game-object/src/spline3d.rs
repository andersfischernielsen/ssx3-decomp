//! `spline3d` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-spline3d-1`): the spline modifier's path loader, path saver and cached path
//! length.
//!
//! The spline modifier stays in guest RAM at its layout: the track reference at `+0`, the node
//! walk count at `+4`, the current node at `+8` and the cached path length at `+0xc`. The
//! world-instance model-set lookup (sets array at `+8`, model-set reference array at `+0x44`,
//! entry node at `+0x24`) and the node/segment chains (next at `+0x64`, spline at `+0x68`, spline
//! segment count at `+0x20`, first segment at `+0x24`, segment length at `+0xc`, segment start
//! distance at `+0x84`) are read through named offsets below. Calls into code that is still
//! register-level (the stream's virtual `v02`/`WriteBytes` slots, `World_GetInstance` and
//! `SplineModifier_GetPathLength`, same-unit included) stay `call_full` calls by address with
//! whole 64-bit argument lanes, so the call logs match the generated bodies'. The float path
//! length is summed with [`FpuF32`] (the PS2 `add.s` order).
//!
//! `SplineModifier_IsNodeVisible` (0x00345638) is native: the node's two box corners (`+0x6c`,
//! `+0x78`) go through the shared graphics-manager box test (`deadfadenode::view_cull`), whose
//! view-data buffer is a `with_stack` buffer of the old frame's size (`0x60` bytes) lent to the
//! slot-43 and slot-93 calls and not read back.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them (the world getter and path-length call), the
//! old scratch `v0` of the float-returning `SplineModifier_GetPathLength` (dead at every caller),
//! and event back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary
//! fixtures never make an event due). Kernel services: none.

use crate::abi::{arg, arg64, ret, set_fret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::deadfadenode::{GP_GRAPHICS, RENDER_FRAME, view_cull, with_stack, write_boxes};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_intersect::object_call_helpers::PathFollower;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const WORLD_GET_INSTANCE: u32 = 0x002d_1bd8;
const SPLINE_MODIFIER_GET_PATH_LENGTH: u32 = 0x0034_54e8;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// The node's bounds: min `x y z` at `+0x6c`, max `x y z` at `+0x78`.
const NODE_BOUNDS: u32 = 0x6c;

/// Stream virtual slots: `{ short delta; short; u32 fn }` at `+8` (`WriteBytes`) and `+0x10`
/// (`v02`).
const STREAM_WRITE_BYTES_SLOT: u32 = 0x08;
/// What a stream moves of a [`PathFollower`]: the id and the index.
const FOLLOWER_STREAM_BYTES: u64 = 8;
const STREAM_V02_SLOT: u32 = 0x10;

/// Loop back-edge heads of the two node walks (`event` resumes at the loop head).
const LOAD_PATH_LOOP_HEAD: u32 = 0x0034_5600;
const PATH_LENGTH_LOOP_HEAD: u32 = 0x0034_5508;

// The world instance's model-set lookup.
const WORLD_SETS: u32 = 0x08;
const MODEL_SET_REFS: u32 = 0x44;
const TRACK_ENTRY_NODE: u32 = 0x24;

// The node / spline / segment chain.
const NODE_NEXT: u32 = 0x64;
const NODE_SPLINE: u32 = 0x68;
const SPLINE_SEGMENT_COUNT: u32 = 0x20;
const SPLINE_FIRST_SEGMENT: u32 = 0x24;
const SEGMENT_NEXT: u32 = 0x64;
const SEGMENT_LENGTH: u32 = 0x0c;
const SEGMENT_START: u32 = 0x84;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- SplineModifier_LoadPath (0x345570). -------------------------------------------------------

/// `void SplineModifier_LoadPath(PathFollower* self, Stream* stream)` (0x345570): let the
/// stream's `v02(self, 8)` slot reload the follower's id and key index (it writes the block: the
/// object is released first), resolve the first track node through the world instance's model-set
/// tables (`sets[ref & 0xff]`, then `refs[ref >> 8] >> 8 << 2`, then `+0x24`), walk `index` nodes
/// through `+0x64`, and keep the path length `SplineModifier_GetPathLength` answers. Leaves the
/// last callee's whole `v0`.
pub fn spline_modifier_load_path(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    let this_lo = this as u32;
    let stream_lo = stream as u32;
    c.release_object(this_lo);

    // stream->v02(self, 8)
    let vt = rd32(c, stream_lo);
    let delta = c.lh(vt.wrapping_add(STREAM_V02_SLOT)) as u32;
    let target = rd32(c, vt.wrapping_add(STREAM_V02_SLOT + 4));
    let receiver = sx(stream_lo.wrapping_add(delta));
    call_full(
        c,
        target,
        [receiver, this, FOLLOWER_STREAM_BYTES, stream, 0, 0, 0, 0],
    )?;

    // World_GetInstance() -> instance cell -> world.
    let cell = call_full(c, WORLD_GET_INSTANCE, [0; 8])?;
    let world = rd32(c, cell as u32);
    let (id, count) = c.read_object(this_lo, |f: &PathFollower| (f.id, f.index as i32));
    let sets = rd32(c, world.wrapping_add(WORLD_SETS));
    let set = rd32(c, sets.wrapping_add((id & 0xff).wrapping_mul(4)));
    let entry = if set != 0 {
        let refs = rd32(c, set.wrapping_add(MODEL_SET_REFS));
        let word = rd32(c, refs.wrapping_add((id >> 8).wrapping_mul(4)));
        (word >> 8) << 2
    } else {
        0
    };
    let mut key = rd32(c, entry.wrapping_add(TRACK_ENTRY_NODE));
    let mut remaining = count;
    while remaining > 0 {
        key = rd32(c, key.wrapping_add(NODE_NEXT));
        remaining -= 1;
        if remaining > 0 && event_due(c) {
            deliver_event_here(c, LOAD_PATH_LOOP_HEAD);
        }
    }
    c.with_view(this_lo, |f: &mut PathFollower| f.key = key);

    let _ = call_full(
        c,
        SPLINE_MODIFIER_GET_PATH_LENGTH,
        [this, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let length = f32::from_bits(c.f[0]);
    c.with_view(this_lo, |f: &mut PathFollower| f.length = length);
    Ok(())
}

// --- SplineModifier_SavePath (0x345538). -------------------------------------------------------

/// `void SplineModifier_SavePath(PathFollower* self, cStream* stream)` (0x345538): write the
/// follower's first 8 bytes through the stream's `WriteBytes` slot (`stream + delta` as `a0`,
/// `self` as `a1`, length `8`, `a3` still holding the whole stream), which copies them out of the
/// block: the object is released first. Leaves the callee's whole `v0`.
pub fn spline_modifier_save_path(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    c.release_object(this as u32);
    let stream_lo = stream as u32;
    let vt = rd32(c, stream_lo);
    let delta = c.lh(vt.wrapping_add(STREAM_WRITE_BYTES_SLOT)) as u32;
    let target = rd32(c, vt.wrapping_add(STREAM_WRITE_BYTES_SLOT + 4));
    let receiver = sx(stream_lo.wrapping_add(delta));
    let _ = call_full(
        c,
        target,
        [receiver, this, FOLLOWER_STREAM_BYTES, stream, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- SplineModifier_GetPathLength (0x3454e8). --------------------------------------------------

/// `float SplineModifier_GetPathLength(PathFollower* self)` (0x3454e8): the spline at
/// `self->node(+8)->spline(+0x68)` has a segment count at `+0x20` and first segment at `+0x24`;
/// walk to the last segment through `+0x64` (when the signed count is greater than 1) and
/// return its start distance (`+0x84`) plus its length (`+0xc`) with PS2 `add.s`.
pub fn spline_modifier_get_path_length(c: &mut Cpu, this: u32) -> FpuF32 {
    let node = c.read_object(this, |f: &PathFollower| f.key);
    let spline = rd32(c, node.wrapping_add(NODE_SPLINE));
    let count = c.lw(spline.wrapping_add(SPLINE_SEGMENT_COUNT)) as i64;
    let mut segment = rd32(c, spline.wrapping_add(SPLINE_FIRST_SEGMENT));
    if 1 < count {
        let mut remaining = (count as u32).wrapping_sub(1);
        loop {
            remaining = remaining.wrapping_sub(1);
            let more = remaining != 0;
            segment = rd32(c, segment.wrapping_add(SEGMENT_NEXT));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, PATH_LENGTH_LOOP_HEAD);
            }
        }
    }
    FpuF32(rd32(c, segment.wrapping_add(SEGMENT_START)))
        + FpuF32(rd32(c, segment.wrapping_add(SEGMENT_LENGTH)))
}

// --- SplineModifier_IsNodeVisible (0x345638). --------------------------------------------------

/// `bool SplineModifier_IsNodeVisible(Node* self)` (0x345638, `cSpline_isVisible`): the graphics
/// manager's box test on the node's bounds (`+0x6c..0x74` min, `+0x78..0x80` max) is not "culled".
pub fn spline_modifier_is_node_visible(c: &mut Cpu, this: u32) -> R<bool> {
    let gp = c.g[GP][0] as u32;
    let gfx = rd32(c, gp.wrapping_add(GP_GRAPHICS));
    with_stack(c, RENDER_FRAME, |c, buf| {
        let mut b = [0u32; 6];
        for (i, w) in b.iter_mut().enumerate() {
            *w = rd32(c, this.wrapping_add(NODE_BOUNDS + 4 * i as u32));
        }
        write_boxes(c, buf, [b[0], b[1], b[2]], [b[3], b[4], b[5]]);
        Ok(view_cull(c, gfx, buf)? ^ 1 != 0)
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_spline_modifier_load_path(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spline_modifier_load_path(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_spline_modifier_save_path(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spline_modifier_save_path(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_spline_modifier_is_node_visible(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = spline_modifier_is_node_visible(c, arg(c, 0)) {
        c.g[V0][0] = v as u64;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_spline_modifier_get_path_length(c: &mut Cpu) {
    let r = spline_modifier_get_path_length(c, arg(c, 0));
    set_fret(c, r);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_5570,
        a_spline_modifier_load_path,
        "SplineModifier_LoadPath",
    ),
    (
        0x0034_5538,
        a_spline_modifier_save_path,
        "SplineModifier_SavePath",
    ),
    (
        0x0034_54e8,
        a_spline_modifier_get_path_length,
        "SplineModifier_GetPathLength",
    ),
    (
        0x0034_5638,
        a_spline_modifier_is_node_visible,
        "SplineModifier_IsNodeVisible",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_intersect::object_call_helpers::make_follower_live;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `spline3d`).
    const GATE: u32 = DATA + 0x2e30;
    const MAGIC: u32 = 0x5e22_0034;

    /// `gp + 0x16c8`: the world-instance cell read by `World_GetInstance` (0x002d1bd8).
    const GP_WORLD_INSTANCE: u32 = 0x16c8;

    // Fixture range: DATA + 0x10000 .. 0x13200.
    const RESULT: u32 = DATA + 0x13000;
    const SELF: u32 = DATA + 0x10000;
    const STREAM: u32 = DATA + 0x10100;
    const VT: u32 = DATA + 0x10200;
    const INSTANCE: u32 = DATA + 0x10300;
    const WORLD: u32 = DATA + 0x10400;
    const SETS: u32 = DATA + 0x10500;
    const SET: u32 = DATA + 0x10600;
    const ENTRY: u32 = DATA + 0x10800;
    const NODES: u32 = DATA + 0x11000;
    const SPLINE: u32 = DATA + 0x12000;
    const SEGMENTS: u32 = DATA + 0x12100;
    /// The path a missing set or reference finds at the null block.
    const LOST_NODES: u32 = DATA + 0x14000;
    const LOST_SPLINE: u32 = DATA + 0x15000;
    /// Room for the references of path numbers above 0xff.
    const REFS: u32 = DATA + 0x16000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    /// `LoadPath`'s callee, the typed one on both sides as in the game: the generated one would
    /// read the block of a live follower.
    fn typed_get_path_length(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            let prev = prev_cell(typed_get_path_length);
            return fall_back(c, prev, ssx3_ee::s11::f_003454e8__generated);
        }
        a_spline_modifier_get_path_length(c);
        // It answers in f0; the tests store v0, where each caller has its own leftover.
        c.g[V0][0] = 0;
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_003454E8),
            typed_get_path_length,
            prev_cell(typed_get_path_length),
        );
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- The follower as a live object. -------------------------------------------------------

    /// The old bodies work on the block: they get the live follower's words.
    fn released(c: &mut Cpu, body: GuestFn) {
        c.release_object(SELF);
        body(c);
    }

    /// The stream of `LoadPath`: it writes `a2` bytes to `a1`.
    fn miss_stream_fills(c: &mut Cpu, target: u32) {
        let (to, len) = (c.g[A1][0] as u32, c.g[A2][0] as usize);
        assert!(
            c.live_object::<PathFollower>(to).is_none(),
            "the block belongs to the stream now"
        );
        let bytes = c.bus.read_bytes(STREAM + 0x40, len);
        c.bus.write_bytes(to, &bytes);
        fakes::fake_call(c, target);
    }

    /// The stream of `SavePath`: it copies `a2` bytes out of `a1`.
    fn miss_stream_copies(c: &mut Cpu, target: u32) {
        let (from, len) = (c.g[A1][0] as u32, c.g[A2][0] as usize);
        assert!(
            c.live_object::<PathFollower>(from).is_none(),
            "the block belongs to the stream now"
        );
        let bytes = c.bus.read_bytes(from, len);
        c.bus.write_bytes(STREAM + 0x40, &bytes);
        fakes::fake_call(c, target);
    }

    /// Two paths of eight keys, each with its own spline over the same segments: the one of
    /// `ENTRY`, and the one the null block's word (guest address 0x24) names.
    fn put_paths(c: &mut Cpu) {
        for (entry, nodes, spline) in [(ENTRY, NODES, SPLINE), (0, LOST_NODES, LOST_SPLINE)] {
            put32(c, entry + TRACK_ENTRY_NODE, nodes);
            for i in 0..8u32 {
                let node = nodes + 0x100 * i;
                let next = if i + 1 < 8 { node + 0x100 } else { 0 };
                put32(c, node + NODE_NEXT, next);
                put32(c, node + NODE_SPLINE, spline);
            }
            put32(c, spline + SPLINE_FIRST_SEGMENT, SEGMENTS);
        }
    }

    // --- SplineModifier_LoadPath. -------------------------------------------------------------
    // Branches: the stream `v02` slot call; model-set lookup with a null set (no_set), a null
    // reference (no_ref), and a valid entry; the node-walk count signed <= 0 (-1 and 0) and
    // positive (1..4); `SplineModifier_GetPathLength`'s own segment walk; the loop's event check
    // is not due at 60 Hz. Whole 64-bit `self`/`stream` lanes are forwarded.

    pair!(
        old_load_path,
        new_load_path,
        |c: &mut Cpu| released(c, ssx3_ee::s11::f_00345570__generated),
        a_spline_modifier_load_path
    );

    #[test]
    fn spline_modifier_load_path_boundary() {
        for live in [false, true] {
            fakes::boundary(old_load_path, new_load_path, 160, &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_5570);

                // The stream's `v02` slot (`+0x10` delta, `+0x14` fn) is a fake.
                put32(c, STREAM, VT);
                put16(c, VT + 0x10, delta_for(seed, &mut r) as u16);
                put32(c, VT + 0x14, FAKE);

                // World_GetInstance() returns the cell whose first word is the world pointer.
                put32(c, GAME_GP + GP_WORLD_INSTANCE, INSTANCE);
                put32(c, INSTANCE, WORLD);
                put32(c, WORLD + WORLD_SETS, SETS);

                let set_idx = r.next_u32() % 4;
                let ref_idx = [0, 1, 2, 3, 0x106, 0x107][(r.next_u32() % 6) as usize];
                let id = (ref_idx << 8) | set_idx;

                let mode = seed % 5;
                let no_set = mode == 0;
                let no_ref = mode == 1;
                put32(c, SETS + 4 * set_idx, if no_set { 0 } else { SET });
                put32(c, SET + MODEL_SET_REFS, REFS);
                let refs_word = if no_ref { 0 } else { (ENTRY >> 2) << 8 };
                put32(c, REFS + 4 * ref_idx, refs_word);
                put_paths(c);

                let segment_count = match (seed / 5) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => 5,
                };
                put32(c, SPLINE + SPLINE_SEGMENT_COUNT, segment_count);
                put32(c, LOST_SPLINE + SPLINE_SEGMENT_COUNT, segment_count + 1);
                for i in 0..8u32 {
                    let seg = SEGMENTS + 0x100 * i;
                    let next = if i + 1 < 8 { seg + 0x100 } else { 0 };
                    put32(c, seg + SEGMENT_NEXT, next);
                    put32(c, seg + SEGMENT_LENGTH, r.edge_f32());
                    put32(c, seg + SEGMENT_START, r.edge_f32());
                }

                let count: i32 = match mode {
                    2 => -1,
                    3 => 0,
                    _ => 1 + ((seed / 5) % 4) as i32,
                };
                // The follower holds another path until the stream writes this id and count.
                put32(c, SELF, id ^ 0x101);
                put32(c, SELF + 0x4, (count + 1) as u32);
                if live {
                    make_follower_live(c, SELF);
                }
                c.hooks.miss = miss_stream_fills;
                put32(c, STREAM + 0x40, id);
                put32(c, STREAM + 0x44, count as u32);

                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | STREAM as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            });
        }
    }

    // The words one follower holds after each of three loads: a path that is there, one that is
    // not (the null block's path), and an index below zero (the first key).
    #[test]
    fn a_follower_loads_one_path_after_another() {
        let mut c = crate::difftest::fresh();
        prepare(&mut c, 0, 0x0034_5570);
        put32(&mut c, STREAM, VT);
        put32(&mut c, VT + 0x14, FAKE);
        put32(&mut c, GAME_GP + GP_WORLD_INSTANCE, INSTANCE);
        put32(&mut c, INSTANCE, WORLD);
        put32(&mut c, WORLD + WORLD_SETS, SETS);
        put32(&mut c, SETS + 4 * 2, SET);
        put32(&mut c, SET + MODEL_SET_REFS, REFS);
        put32(&mut c, REFS + 4 * 0x106, (ENTRY >> 2) << 8);
        put_paths(&mut c);
        put32(&mut c, SPLINE + SPLINE_SEGMENT_COUNT, 1);
        put32(&mut c, LOST_SPLINE + SPLINE_SEGMENT_COUNT, 2);
        for (i, (start, len)) in [(0.0f32, 30.0f32), (30.0, 12.0)].into_iter().enumerate() {
            let seg = SEGMENTS + 0x100 * i as u32;
            put32(&mut c, seg + SEGMENT_NEXT, seg + 0x100);
            put32(&mut c, seg + SEGMENT_START, start.to_bits());
            put32(&mut c, seg + SEGMENT_LENGTH, len.to_bits());
        }
        c.hooks.miss = miss_stream_fills;
        for (id, index, key, length) in [
            (0x0001_0602, 3, NODES + 0x300, 30.0),
            (0x0001_0601, 1, LOST_NODES + 0x100, 42.0),
            (0x0001_0602, -1i32 as u32, NODES, 30.0),
        ] {
            make_follower_live(&mut c, SELF);
            put32(&mut c, STREAM + 0x40, id);
            put32(&mut c, STREAM + 0x44, index);
            assert!(spline_modifier_load_path(&mut c, SELF as u64, STREAM as u64).is_ok());
            let held = c.read_object(SELF, |f: &PathFollower| (f.id, f.index, f.key, f.length));
            assert_eq!(held, (id, index, key, length));
            assert!(c.live_object::<PathFollower>(SELF).is_none());
        }
    }

    // --- SplineModifier_SavePath. -------------------------------------------------------------
    // Straight line (no branches): the stream's `WriteBytes` slot call with the signed delta,
    // whole `self`/`stream` lanes (`a3` keeps the stream), and the `self` buffer.

    pair!(
        old_save_path,
        new_save_path,
        |c: &mut Cpu| released(c, ssx3_ee::s11::f_00345538__generated),
        a_spline_modifier_save_path
    );

    #[test]
    fn spline_modifier_save_path_boundary() {
        for live in [false, true] {
            fakes::boundary(old_save_path, new_save_path, 64, &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_5538);
                put32(c, STREAM, VT);
                put16(c, VT + 0x08, delta_for(seed, &mut r) as u16);
                put32(c, VT + 0x0c, FAKE);
                let (id, index) = (0x0001_0600 | r.next_u32() % 0x100, 1 + r.next_u32() % 9);
                for (i, word) in [id, index, NODES, r.edge_f32()].into_iter().enumerate() {
                    put32(c, SELF + 4 * i as u32, word);
                }
                if live {
                    make_follower_live(c, SELF);
                }
                c.hooks.miss = miss_stream_copies;
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | STREAM as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            });
        }
    }

    // --- SplineModifier_GetPathLength. --------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Branches:
    // segment count signed -1, 0, 1 (no walk) and 2, 3, 5, 8 (walk to the last segment); edge
    // floats for the PS2 `add.s` at the end; the loop's event check is not due at 60 Hz.

    fn old_get_path_length(c: &mut Cpu) {
        released(c, ssx3_ee::s11::f_003454e8__generated);
        let v = c.f[0];
        c.bus.write32(RESULT, v);
    }

    fn new_get_path_length(c: &mut Cpu) {
        a_spline_modifier_get_path_length(c);
        let v = c.f[0];
        c.bus.write32(RESULT, v);
    }

    #[test]
    fn spline_modifier_get_path_length_boundary() {
        fakes::boundary_mapped(
            old_get_path_length,
            new_get_path_length,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_54e8);

                put32(c, SELF + 0x8, NODES);
                if r.next_u32() % 2 == 0 {
                    make_follower_live(c, SELF);
                }
                put32(c, NODES + NODE_SPLINE, SPLINE);
                let count = match seed % 7 {
                    0 => 0xffff_ffff,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 5,
                    _ => 8,
                };
                put32(c, SPLINE + SPLINE_SEGMENT_COUNT, count);
                put32(c, SPLINE + SPLINE_FIRST_SEGMENT, SEGMENTS);
                for i in 0..8u32 {
                    let seg = SEGMENTS + 0x100 * i;
                    let next = if i + 1 < 8 { seg + 0x100 } else { 0 };
                    put32(c, seg + SEGMENT_NEXT, next);
                    put32(c, seg + SEGMENT_LENGTH, r.edge_f32());
                    put32(c, seg + SEGMENT_START, r.edge_f32());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SplineModifier_IsNodeVisible. ----------------------------------------------------------
    // Branches: the cull test answers 1 (culled: not visible) and anything else (visible); the
    // view call gets the hidden out pointer that the cull test receives in a3 (stack pointers
    // compare equal); random corner words are copied raw into the boxes (w = 1.0).

    const NV: u32 = DATA + 0x13400;
    const NV_CULL: u32 = NV;
    const NV_NODE: u32 = NV + 0x100;
    const NV_GFX: u32 = NV + 0x300;
    const NV_VT: u32 = NV + 0x400;
    const NV_CULL_FN: u32 = FAKE + 0x10;

    fn node_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == NV_CULL_FN {
            match c.bus.read32(NV_CULL) {
                1 => return fakes::Map::AsWith(*r, 1),
                2 => return fakes::Map::AsWith(*r, 0x0000_0001_0000_0000),
                3 => return fakes::Map::AsWith(*r, 0),
                _ => {}
            }
        }
        fakes::Map::Keep
    }

    #[test]
    fn spline_modifier_is_node_visible_boundary() {
        fakes::boundary_mapped(
            old_is_node_visible,
            new_is_node_visible,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0034_5638);
                put32(c, GAME_GP + 0x2a90, NV_GFX);
                put32(c, NV_GFX + 0x10d8, NV_VT);
                for (off, f) in [(0x158u32, FAKE), (0x2e8, NV_CULL_FN)] {
                    put16(c, NV_VT + off, delta_for(seed + off, &mut r) as u16);
                    put32(c, NV_VT + off + 4, f);
                }
                for i in 0..0x30u32 {
                    put32(c, NV_NODE + 4 * i, r.next_u32());
                }
                put32(c, NV_CULL, seed % 4);
                c.g[A0][0] = high_bits(&mut r, seed) | NV_NODE as u64;
            },
            node_map,
            &[],
        );
    }

    pair!(
        old_is_node_visible,
        new_is_node_visible,
        ssx3_ee::s11::f_00345638__generated,
        a_spline_modifier_is_node_visible
    );
}
