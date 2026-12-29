//! `object_frame_evaluation`: native evaluation of an object's animation frame
//! (`docs/plans/single-loop.md`, cluster n10, list `list-n10-frame-evaluation`): the
//! `IntersectInfo` key search over a channel's segments, the channel polynomial evaluation, the
//! rotation matrix built from the evaluated angles, and the per-part matrix products of
//! `AnimCombo`.
//!
//! The info records, their actions, channels, segments and cursors, and the combo, its instance
//! model and its item and matrix arrays stay in guest RAM where the register-level code still
//! reads them, through the named offsets below. The key search (`FindKeySegment`) is the leaf
//! `Evaluate` calls when the cursor's cached segment does not hold the time; `Evaluate` and
//! `EvaluateMatrix` are the vtable slot 2 methods `AnimObject_v52` calls for every item. The
//! callees that are not in this list (`AnimObject_v52`, `IntersectInfo_MulMatrix`) and the ones
//! in it that another body of the list calls are still called by address, as the old
//! bodies did, so that their register-level or typed implementations and the call log stay
//! observable (after the old bodies are deleted the in-list calls can become direct calls).
//!
//! `FindKeySegment(channel, cursor; f12 = time)` bumps the cursor word, tries the segment it names
//! (`start <= time < end`, the PS2 total order of the FPU compares), else restarts the scan from
//! the first segment with the cursor at 0 and walks forward until a segment's end is above the
//! time or the next-to-last segment is reached (the last one when nothing holds the time). The
//! whole `v0` is the sign-extended segment address. The reads are fresh, in the old order (the
//! cursor is a value in `find_key_segment_value`; the register-level adapter reads and stores
//! the word around it).
//!
//! `Evaluate(info; f12 = time)` walks the 16 bits of the action's mask (the action pointer and its
//! mask are read again for every bit, the channel pointer array once). A set bit takes the next
//! channel and the next cursor word (both compacted: clear bits consume neither) and evaluates
//! the cubic `((k0 t + k1) t + k2) t + k3` of the cached segment, or of the one `FindKeySegment`
//! finds (called with the whole 64-bit `info` register as the first cursor, then the cursors
//! `+4` on, `f12 = time` on every call); the result goes to the next output word, which advances
//! for every bit (`info + 0x44`, 16 floats; the translation is outputs 0..2 and the rotation in
//! degrees outputs 3..5).
//!
//! `EvaluateMatrix(info; f12 = time)` evaluates, then turns the rotation (negated, times the
//! degrees-to-radians constant at `gp - 0x2a90`) into sines and cosines with the pure
//! `Math_SinCos` core (`ssx3_game_util::math_sincos::sin_cos`, one call per axis), and writes the
//! 3x3 rotation rows at +0x90, +0xa0 and +0xb0 (a zero fourth lane each), the translation row
//! (outputs 0..2, `1.0`) at +0xc0. The multiplications and additions keep the old operand
//! structure (FPU single, truncating like the VU, never fused).
//!
//! `AnimCombo_v52(this)` first updates its embedded `AnimObject` (`this + 0x34`), then (when
//! the item array exists and the combo's flags ask for it: byte 0x14, or bytes 0x17 and 0x15) walks
//! the instance's model parts: each part whose info is active (word at +0x1c) multiplies the next
//! item's matrix by the next matrix of the combo's matrix array (`IntersectInfo_MulMatrix(item,
//! matrix)`, a VU0 macro leaf in the generated code, not typed here: it stays a guest call, so no
//! VU state is written here). The item
//! and matrix array pointers and the model's count are read again for every part, the instance,
//! the model and the parts pointer once.
//!
//! Whole registers: the pointers handed to callees are sign-extended words, the first cursor of
//! `Evaluate` and the object of `EvaluateMatrix` are the whole `a0`; every other use of an
//! address argument is its low word (`this + offset` arithmetic wraps on the low word).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (the old bodies'
//! register saves and the `Math_SinCos` buffers of `EvaluateMatrix`, which are Rust locals now),
//! `HI`/`LO` of the `mult`, the `Math_SinCos` leftovers (`f0`, `f1`, `v0`, `v1`, the FPU
//! condition bit), the stale `a1`..`a3` / `t0`..`t3` the old bodies leave for
//! callees that do not read them (the typed side passes zeros), the FPU leftovers of the
//! temporaries (`f0`..`f11`, `f14`..), the FPU flags, and the dead read of the channel word for a
//! clear mask bit. `f12` and `f13` are call ABI registers and stay compatible: every callee sees
//! the `f12` the old body gave it and the `f13` the previous callee left, and `EvaluateMatrix`
//! leaves `f12` = `-sin(x) * cos(y)` and `f13` = the translation's y bits as the old body did.
//! None of the four bodies touches VU0 (VF, ACC, I, Q, VI) or kernel services.

use crate::abi::{arg64, farg};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{read_frame, with_frame, with_frame_matrix};
use ssx3_game_util::math_sincos::sin_cos;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `AnimObject_v52(this)`: the embedded object's update (reads `a0`).
const ANIM_OBJECT_V52: u32 = 0x0034_e348;
/// `IntersectInfo_Evaluate(info; f12 = time)`.
const EVALUATE: u32 = 0x0035_1538;
/// `IntersectInfo_MulMatrix(item, matrix)` (reads `a0`, `a1`).
const MUL_MATRIX: u32 = 0x0035_1948;
/// `IntersectInfo_FindKeySegment(channel, cursor; f12 = time)`: the segment address in `v0`.
const FIND_KEY_SEGMENT: u32 = 0x0035_1a80;

// --- Guest layouts. ----------------------------------------------------------------------------

/// `IntersectInfo` (0xd0 bytes): 16 cursor words at +0 (one per set mask bit, compacted), the
/// action at +0x40, 16 output floats at +0x44 (outputs 0..2 the translation, 3..5 the rotation
/// in degrees), the vtable at +0x84, and the matrix (four rows of four floats) at +0x90, the
/// fourth row the translation.
#[cfg(test)]
const INFO_ACTION: u32 = 0x40;
#[cfg(test)]
const INFO_OUT: u32 = 0x44;
#[cfg(test)]
const INFO_ROTATION: u32 = 0x50;
/// The action: the channel mask (bit `n` = output `n` is animated) and the array of channel
/// pointers, one per set bit.
const ACTION_MASK: u32 = 0x18;
const ACTION_CHANNELS: u32 = 0x20;
/// A channel: the segment count and the segment array pointer; a segment (0x18 bytes): the
/// four polynomial coefficients (highest degree first), the start and the end time.
const CHANNEL_COUNT: u32 = 0x00;
const CHANNEL_SEGMENTS: u32 = 0x04;
const SEGMENT_START: u32 = 0x10;
const SEGMENT_END: u32 = 0x14;
const SEGMENT_STRIDE: u32 = 0x18;
/// The game's `gp`: the `.lit4` degrees-to-radians constant is read at `gp - 0x2a90`.
const GP_BASE: u32 = 0x004a_30f0;
const LIT_DEG_TO_RAD: u32 = 0x2a90;

/// `AnimCombo`: three flag bytes (0x14, 0x15, 0x17), the embedded `AnimObject` (an address), the
/// instance, the item array (0xd0 bytes each) and the matrix array (0x40 bytes each).
const COMBO_FLAG_14: u32 = 0x14;
const COMBO_FLAG_15: u32 = 0x15;
const COMBO_FLAG_17: u32 = 0x17;
const COMBO_ANIM_OBJECT: u32 = 0x34;
const COMBO_INSTANCE: u32 = 0x60;
const COMBO_ITEMS: u32 = 0x7c;
const COMBO_MATRICES: u32 = 0x84;
const ITEM_STRIDE: u32 = 0xd0;
const MATRIX_STRIDE_SHIFT: u32 = 6;
/// The instance's model, the model's part count and part array (0x10 bytes each), a part's info
/// pointer (+8) and the info's active word (+0x1c).
const INSTANCE_MODEL: u32 = 0x80;
const MODEL_COUNT: u32 = 0x04;
const MODEL_PARTS: u32 = 0x08;
const PART_INFO: u32 = 0x08;
const PART_STRIDE: u32 = 0x10;
const PART_ACTIVE: u32 = 0x1c;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// `base + off` on the low word (the machine's `addu`).
fn at(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

/// Call the guest function at `f` with the whole registers `a` (`a0`..`a3`; the registers `a`
/// does not reach are zeroed, so nothing stale gets through); its whole `v0`.
fn call_regs(c: &mut Cpu, f: u32, a: &[u64]) -> R<u64> {
    for (i, reg) in [A0, A1, A2, A3].into_iter().enumerate() {
        c.g[reg][0] = a.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Finish a function with a result: the whole 64-bit `v0` and the caller's return address back
/// (nothing if a callee unwound).
fn done64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// [`done64`] for a function with no result.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `segment.start <= time < segment.end` (the end is read only when the start does not rule the
/// segment out).
fn segment_holds(c: &mut Cpu, segment: u32, time: FpuF32) -> bool {
    rdf(c, at(segment, SEGMENT_START)).le(time) && time.lt(rdf(c, at(segment, SEGMENT_END)))
}

// --- AnimCombo. --------------------------------------------------------------------------------

/// `AnimCombo_v52(this)` (0x359140): update the embedded object, then multiply the matrix of
/// every active part's item by the combo's next matrix.
pub fn anim_combo_v52(c: &mut Cpu, this: u32) -> R<()> {
    call_regs(c, ANIM_OBJECT_V52, &[sx(at(this, COMBO_ANIM_OBJECT))])?;
    if rd32(c, at(this, COMBO_ITEMS)) == 0 {
        return Ok(());
    }
    let updates = c.lb(at(this, COMBO_FLAG_14)) != 0;
    if !updates && (c.lb(at(this, COMBO_FLAG_17)) == 0 || c.lb(at(this, COMBO_FLAG_15)) == 0) {
        return Ok(());
    }
    let instance = rd32(c, at(this, COMBO_INSTANCE));
    let model = rd32(c, at(instance, INSTANCE_MODEL));
    if (rd32(c, at(model, MODEL_COUNT)) as i32) <= 0 {
        return Ok(());
    }
    let mut part = rd32(c, at(model, MODEL_PARTS));
    let mut active = 0u32;
    let mut index = 0i32;
    loop {
        let info = rd32(c, at(part, PART_INFO));
        if rd32(c, at(info, PART_ACTIVE)) != 0 {
            let item =
                rd32(c, at(this, COMBO_ITEMS)).wrapping_add(active.wrapping_mul(ITEM_STRIDE));
            let matrix =
                rd32(c, at(this, COMBO_MATRICES)).wrapping_add(active << MATRIX_STRIDE_SHIFT);
            active = active.wrapping_add(1);
            call_regs(c, MUL_MATRIX, &[sx(item), sx(matrix)])?;
        }
        index = index.wrapping_add(1);
        if index >= rd32(c, at(model, MODEL_COUNT)) as i32 {
            return Ok(());
        }
        part = at(part, PART_STRIDE);
    }
}

// --- IntersectInfo. ----------------------------------------------------------------------------

/// `IntersectInfo_EvaluateMatrix(this; f12 = time)` (0x351800): evaluate the channels, then build
/// the rotation rows from the evaluated angles and copy the translation.
pub fn intersect_info_evaluate_matrix(c: &mut Cpu, this: u64, time: FpuF32) -> R<()> {
    let info = this as u32;
    c.f[12] = time.0;
    call_regs(c, EVALUATE, &[this])?;
    let to_radians = lit(c, LIT_DEG_TO_RAD);
    let (rotation, translation) = read_frame(c, info, |f| {
        (
            [f.vals[3], f.vals[4], f.vals[5]].map(|v| FpuF32(v.to_bits())),
            [f.vals[0], f.vals[1], f.vals[2]].map(f32::to_bits),
        )
    });
    let angles: [FpuF32; 3] = rotation.map(|r| -r * to_radians);
    let [(sin_x, cos_x), (sin_y, cos_y), (sin_z, cos_z)] = angles.map(sin_cos);

    let sin_x_sin_y = sin_x * sin_y;
    let cos_x_sin_y = cos_x * sin_y;
    let cos_x_sin_z = cos_x * sin_z;
    let minus_sin_x_cos_y = (-sin_x) * cos_y;
    let rows = [
        [cos_y * cos_z, (-cos_y) * sin_z, sin_y],
        [
            sin_x_sin_y * cos_z + cos_x_sin_z,
            cos_x * cos_z - sin_x_sin_y * sin_z,
            minus_sin_x_cos_y,
        ],
        [
            sin_x * sin_z - cos_x_sin_y * cos_z,
            cos_x_sin_z * sin_y + sin_x * cos_z,
            cos_x * cos_y,
        ],
    ];
    with_frame_matrix(c, info, |f| {
        for (k, row) in rows.into_iter().enumerate() {
            for (j, v) in row.into_iter().enumerate() {
                f.matrix[4 * k + j] = f32::from_bits(v.0);
            }
            f.matrix[4 * k + 3] = 0.0;
        }
        for (j, v) in translation.into_iter().enumerate() {
            f.matrix[12 + j] = f32::from_bits(v);
        }
        f.matrix[15] = 1.0;
    });
    c.f[12] = minus_sin_x_cos_y.0;
    c.f[13] = translation[1];
    Ok(())
}

/// `IntersectInfo_Evaluate(this; f12 = time)` (0x351538): evaluate the animated outputs.
pub fn intersect_info_evaluate(c: &mut Cpu, this: u64, time: FpuF32) -> R<()> {
    let info = this as u32;
    let action = read_frame(c, info, |f| f.record);
    let mut channels = rd32(c, at(action, ACTION_CHANNELS));
    let mut cursor = this;
    // The index of the next cursor word (one per set bit, compacted).
    let mut next_key = 0usize;
    for bit in 0..16usize {
        let (action, key) = read_frame(c, info, |f| (f.record, f.seg[next_key.min(15)]));
        if rd32(c, at(action, ACTION_MASK)) & (1 << bit) != 0 {
            let channel = rd32(c, channels);
            let entries = rd32(c, at(channel, CHANNEL_SEGMENTS));
            let mut segment = entries.wrapping_add(key.wrapping_mul(SEGMENT_STRIDE));
            c.f[12] = time.0;
            let this_cursor = cursor;
            channels = at(channels, 4);
            cursor = sx(at(cursor as u32, 4));
            next_key += 1;
            if !segment_holds(c, segment, time) {
                // The key search writes the cursor word: its bytes are the callee's meanwhile.
                segment = c.lend_span(this_cursor as u32, 4, |c| {
                    call_regs(c, FIND_KEY_SEGMENT, &[sx(channel), this_cursor])
                })? as u32;
            }
            let [k0, k1, k2, k3] = [0u32, 4, 8, 12].map(|off| rdf(c, at(segment, off)));
            let value = ((k0 * time + k1) * time + k2) * time + k3;
            with_frame(c, info, |f| f.vals[bit] = f32::from_bits(value.0));
        }
    }
    Ok(())
}

/// The value core of `IntersectInfo_FindKeySegment`: the segment of `channel` that holds `time`,
/// trying the one after `cursor` first, and the new cursor; the address of the last segment when
/// none holds it (a channel with no segments gives its entry pointer).
pub fn find_key_segment_value(c: &mut Cpu, channel: u32, cursor: u32, time: FpuF32) -> (u32, u32) {
    let next = cursor.wrapping_add(1);
    let count = rd32(c, at(channel, CHANNEL_COUNT)) as i32;
    let entries = rd32(c, at(channel, CHANNEL_SEGMENTS));
    if (next as i32) < count {
        let segment = entries.wrapping_add(next.wrapping_mul(SEGMENT_STRIDE));
        if segment_holds(c, segment, time) {
            return (segment, next);
        }
    }
    let mut cursor = 0u32;
    let mut segment = entries;
    let last = count.wrapping_sub(1);
    if last <= 0 {
        return (segment, cursor);
    }
    loop {
        if time.lt(rdf(c, at(segment, SEGMENT_END))) {
            return (segment, cursor);
        }
        cursor = cursor.wrapping_add(1);
        segment = at(segment, SEGMENT_STRIDE);
        if (cursor as i32) >= last {
            return (segment, cursor);
        }
    }
}

/// `IntersectInfo_FindKeySegment(channel, cursor; f12 = time)` (0x351a80): the register-level
/// form of [`find_key_segment_value`] over the cursor word at `cursor` (the caller lends the
/// word when it lies in a typed frame).
pub fn intersect_info_find_key_segment(
    c: &mut Cpu,
    channel: u32,
    cursor: u32,
    time: FpuF32,
) -> u32 {
    let key = rd32(c, cursor);
    let (segment, key) = find_key_segment_value(c, channel, key, time);
    wr32(c, cursor, key);
    segment
}

// --- Override adapters. ------------------------------------------------------------------------

fn a_anim_combo_v52(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_combo_v52(c, arg64(c, 0) as u32);
    done_void(c, ra, r);
}

fn a_intersect_info_evaluate_matrix(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = intersect_info_evaluate_matrix(c, arg64(c, 0), farg(c, 0));
    done_void(c, ra, r);
}

fn a_intersect_info_evaluate(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = intersect_info_evaluate(c, arg64(c, 0), farg(c, 0));
    done_void(c, ra, r);
}

fn a_intersect_info_find_key_segment(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let segment =
        intersect_info_find_key_segment(c, arg64(c, 0) as u32, arg64(c, 1) as u32, farg(c, 0));
    done64(c, ra, Ok(sx(segment)));
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0035_1538,
        a_intersect_info_evaluate,
        "IntersectInfo_Evaluate",
    ),
    (
        0x0035_1800,
        a_intersect_info_evaluate_matrix,
        "IntersectInfo_EvaluateMatrix",
    ),
    (
        0x0035_1a80,
        a_intersect_info_find_key_segment,
        "IntersectInfo_FindKeySegment",
    ),
    (0x0035_9140, a_anim_combo_v52, "AnimCombo_v52"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, elf_image, fill};

    const SEEDS: u32 = 300;
    /// This list's gate word (the real bodies run when it is off) and magic.
    const GATE: u32 = DATA + 0x83d0;
    const MAGIC: u32 = 0x5e0a_003d;

    // Fake bookkeeping (scratch `DATA + 0x10000..0x40000`): the journal count, the call index at
    // which a fake unwinds, the mask of the fakes that answer (the others run the real callee),
    // the float-register clobber seed, the call counter of each fake id, the outcome the wrappers
    // store, the writes a fake makes after journaling (`{address, value}` per id), the scripts
    // (16 whole answers per id, `0x80` each) and the journal (256 records of 0x100 bytes).
    const CNT: u32 = DATA + 0x1_0000;
    const UNWIND_AT: u32 = DATA + 0x1_0004;
    const ENABLED: u32 = DATA + 0x1_0008;
    const CLOBBER: u32 = DATA + 0x1_000c;
    const COUNTERS: u32 = DATA + 0x1_0010;
    const RESULT: u32 = DATA + 0x1_0100;
    const MUTATION: u32 = DATA + 0x1_0200;
    const SCRIPT: u32 = DATA + 0x1_1000;
    const JOURNAL: u32 = DATA + 0x3_0000;

    // The fakes and the registers the real callee consumes (journaled whole; the others may be
    // stale): `AnimObject_v52` `a0` (its time comes from memory); `IntersectInfo_MulMatrix` `a0`,
    // `a1`; `FindKeySegment` `a0`, `a1`, `f12`; `IntersectInfo_Evaluate` `a0`, `f12`.
    const ID_ANIM_OBJECT: u32 = 1;
    const ID_MUL: u32 = 2;
    const ID_FIND: u32 = 3;
    const ID_EVAL: u32 = 4;
    /// `Math_SinCos`: never faked; the old `EvaluateMatrix` calls the real leaf, the typed one the
    /// pure core inline.
    const SIN_COS: u32 = 0x0031_be50;

    // The key search scene (a channel, a cursor word and 8 segments with junk around them).
    const CH: u32 = DATA + 0x1_4000;
    const CUR: u32 = DATA + 0x1_4040;
    const SEG: u32 = DATA + 0x1_4200;

    // The evaluation scene: the info, two actions with their channel pointer arrays (the second
    // array shifted by five channels), 16 channels of 0x40 bytes and 16 segment pools of 0x100.
    const INFO: u32 = DATA + 0x1_4000;
    const INFO_SIZE: u32 = 0xd0;
    const ACTIONS: [u32; 2] = [DATA + 0x1_4400, DATA + 0x1_4500];
    const PTRS: [u32; 2] = [DATA + 0x1_4600, DATA + 0x1_4700];
    const CHANNELS: u32 = DATA + 0x1_5000;
    const SEGMENTS: u32 = DATA + 0x1_6000;

    // The combo scene: the combo, two instances with their models, parts and the part infos
    // (0x40 bytes each, 8 per model), two item arrays (8 x 0xd0) and two matrix arrays (8 x 0x40).
    const COMBO: u32 = DATA + 0x1_4000;
    const COMBO_SIZE: u32 = 0x90;
    const INSTS: [u32; 2] = [DATA + 0x1_4100, DATA + 0x1_4200];
    const MODELS: [u32; 2] = [DATA + 0x1_4300, DATA + 0x1_4400];
    const PARTS: [u32; 2] = [DATA + 0x1_4500, DATA + 0x1_4600];
    const INFOS: u32 = DATA + 0x1_4800;
    const ITEMS: [u32; 2] = [DATA + 0x1_5000, DATA + 0x1_5800];
    const MTXS: [u32; 2] = [DATA + 0x1_6000, DATA + 0x1_6400];

    /// Whole-register answers of the fakes: mostly zero, low word zero with the upper word set,
    /// all ones, negative words, a pointer.
    const ANSWERS: [u64; 10] = [
        0,
        0,
        0,
        0x1_0000_0000,
        0xffff_ffff_0000_0000,
        !0,
        0x8000_0000,
        0xffff_ffff_8000_0000,
        0x1234_5678_9abc_def0,
        0x0080_5c40,
    ];
    /// Segment counts: none, one, a few, the pool's size, negative.
    const COUNTS: [i32; 10] = [0, 1, 2, 3, 4, 5, 6, 8, 8, -1];
    /// The times and the segment bounds (the bounds run on: segment `s` covers
    /// `BOUNDS[s]..BOUNDS[s + 1]`).
    const TIMES: [f32; 16] = [
        -3.0, -2.0, -1.0, -0.5, 0.0, 0.25, 0.5, 1.0, 1.5, 2.0, 3.0, 4.0, 5.0, 7.9, 8.0, 9.0,
    ];
    const BOUNDS: [f32; 10] = [-2.0, -1.0, -0.5, 0.0, 0.5, 1.0, 2.0, 3.0, 5.0, 8.0];
    /// Channel masks (the upper half is ignored; the others are random).
    const MASKS: [u32; 8] = [0, 0xffff, 0x8000, 1, 0xaaaa, 0x5555, 0x00ff, 0xff00];
    /// Rotation angles in degrees.
    const ANGLES: [f32; 8] = [0.0, 30.0, 45.0, 90.0, 180.0, -90.0, 360.0, 720.0];
    /// Active words of a part info.
    const ACTIVE: [u32; 6] = [1, 5, 0x100, 0x8000_0000, 0xffff_ffff, 0x0001_0000];

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn put64(c: &mut Cpu, at: u32, v: u64) {
        c.bus.write64(at, v);
    }

    fn word64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    /// An argument register for the low word `v`: sign-extended, one time in four with a random
    /// upper half (the bodies use the low word of a pointer argument only, except the first
    /// cursor of `Evaluate` and the object it passes on).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 4 {
            0 => (r.next_u32() as u64) << 32 | v as u64,
            _ => sx(v),
        }
    }

    // A float from a small pool, an edge float one time in six.
    fn small_f(r: &mut Rng) -> u32 {
        let edge = r.edge_f32();
        if r.next_u32() % 6 == 0 {
            edge
        } else {
            pick(r, &[-3.0f32, -1.0, -0.5, 0.0, 0.5, 1.0, 2.0, 4.0]).to_bits()
        }
    }

    // A time: from the pool, an edge float one time in eight.
    fn time_f(r: &mut Rng) -> u32 {
        let edge = r.edge_f32();
        if r.next_u32() % 8 == 0 {
            edge
        } else {
            pick(r, &TIMES).to_bits()
        }
    }

    // A seed for the float-register clobber of the fakes (half of the seeds: none).
    fn clobber_seed(r: &mut Rng) -> u32 {
        if r.next_u32() % 2 == 0 {
            r.next_u32() | 1
        } else {
            0
        }
    }

    // --- The fakes (gated by `GATE`: the real bodies run when it is off, and for the ids the
    // fixture leaves out of `ENABLED`). -------------------------------------------------------------

    // One journal record (0x100 bytes): the fake's id and the first `a` of `a0`..`a3` its real
    // callee reads (whole 64 bits; the others are not recorded: a stale register the callee never
    // reads may differ), `f12` when it is read. The two sides must write the same record.
    fn journal(c: &mut Cpu, id: u32, a: usize, f12: bool) -> u32 {
        let n = c.bus.read32(CNT);
        c.bus.write32(CNT, n.wrapping_add(1));
        let at = JOURNAL + 0x100 * (n % 256);
        c.bus.write64(at, id as u64);
        for i in 0..4 {
            let v = if i < a { c.g[A0 + i][0] } else { 0 };
            c.bus.write64(at + 8 + 8 * i as u32, v);
        }
        let f = if f12 { c.f[12] as u64 } else { 0 };
        c.bus.write64(at + 0x48, f);
        n
    }

    // With the clobber seed set, a fake call leaves the float temporaries as a callee that uses
    // them would: a pseudo-random half of `f0`..`f5` and `f12`..`f15` overwritten, from the seed,
    // the fake's id and the journal index (the same on both sides). `f20` and up (callee-saved)
    // stay: a body may only rely on those across a call.
    fn clobber(c: &mut Cpu, id: u32, cnt: u32) {
        let seed = c.bus.read32(CLOBBER);
        if seed == 0 {
            return;
        }
        let mut h = ((seed as u64) << 32 | (id as u64) << 16 | cnt as u64)
            .wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut word = || {
            h ^= h << 13;
            h ^= h >> 7;
            h ^= h << 17;
            h as u32
        };
        for reg in [0usize, 1, 2, 3, 4, 5, 12, 13, 14, 15] {
            let (v, take) = (word(), word());
            if take & 1 != 0 {
                c.f[reg] = v;
            }
        }
    }

    // A fake call: journal the registers the real callee consumes, take the next scripted whole
    // answer, make the write the fixture asked for (a callee that changes a field), return (or
    // unwind at the chosen call index).
    fn behave(c: &mut Cpu, id: u32) {
        let (a, f12) = match id {
            ID_ANIM_OBJECT => (1, false),
            ID_MUL => (2, false),
            ID_EVAL => (1, true),
            _ => (2, true),
        };
        let cnt = journal(c, id, a, f12);
        let n = c.bus.read32(COUNTERS + 4 * id);
        c.bus.write32(COUNTERS + 4 * id, n.wrapping_add(1));
        let v = c.bus.read64(SCRIPT + 0x80 * id + 8 * (n % 16));
        clobber(c, id, cnt);
        let write = MUTATION + 0x10 * id;
        let (to, with) = (c.bus.read32(write), c.bus.read32(write + 4));
        if to != 0 {
            c.bus.write32(to, with);
        }
        c.g[V0][0] = v;
        c.pc = if cnt == c.bus.read32(UNWIND_AT) {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $id:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC || (c.bus.read32(ENABLED) >> $id) & 1 == 0 {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    behave(c, $id)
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

    gated_fakes! {
        fake_anim_object s11 OVERRIDE_0034E348 f_0034e348__generated ID_ANIM_OBJECT;
        fake_mul s11 OVERRIDE_00351948 f_00351948__generated ID_MUL;
        fake_find s11 OVERRIDE_00351A80 f_00351a80__generated ID_FIND;
        fake_eval s11 OVERRIDE_00351538 f_00351538__generated ID_EVAL;
    }

    // --- The fixtures. ---------------------------------------------------------------------------

    // Open the gate, let the fakes in `ids` answer on half of the seeds each (the real callees
    // run for the others), those in `always` on all, and on one seed in four make the fake call
    // with the index 0..3 unwind.
    fn arm_random(c: &mut Cpu, r: &mut Rng, ids: &[u32], always: &[u32]) {
        arm(c);
        c.bus.write32(CNT, 0);
        let mut mask = 0;
        for &id in always {
            mask |= 1 << id;
        }
        for &id in ids {
            if r.next_u32() % 2 == 0 {
                mask |= 1 << id;
            }
        }
        put32(c, ENABLED, mask);
        let at = if r.next_u32() % 4 == 0 {
            r.next_u32() % 4
        } else {
            u32::MAX
        };
        put32(c, UNWIND_AT, at);
        let seed = clobber_seed(r);
        put32(c, CLOBBER, seed);
    }

    // Make fake `id` write `value` to `addr` after it is journaled (and let it answer).
    fn mutate(c: &mut Cpu, id: u32, addr: u32, value: u32) {
        put32(c, MUTATION + 0x10 * id, addr);
        put32(c, MUTATION + 0x10 * id + 4, value);
        let mask = c.bus.read32(ENABLED);
        put32(c, ENABLED, mask | 1 << id);
    }

    // The scripted whole answers of fake `id`.
    fn script(c: &mut Cpu, r: &mut Rng, id: u32) {
        for n in 0..16 {
            let v = pick(r, &ANSWERS);
            put64(c, SCRIPT + 0x80 * id + 8 * n, v);
        }
    }

    // The answers of the key search fake: a segment address in some pool (a whole register, the
    // upper half random one time in three).
    fn find_script(c: &mut Cpu, r: &mut Rng) {
        for n in 0..16 {
            let low = pool(r.next_u32() % 16) + SEGMENT_STRIDE * (r.next_u32() % 8);
            let v = if r.next_u32() % 3 == 0 {
                (r.next_u32() as u64) << 32 | low as u64
            } else {
                sx(low)
            };
            put64(c, SCRIPT + 0x80 * ID_FIND + 8 * n, v);
        }
    }

    fn chan(j: u32) -> u32 {
        CHANNELS + 0x40 * j
    }

    fn pool(j: u32) -> u32 {
        SEGMENTS + 0x100 * j
    }

    // `n` segments at `at` (0x18 bytes each): the coefficients, then the start and the end. Three
    // seeds in four the bounds run on (a segment ends where the next starts), the others are
    // random; a bound is an edge float one time in ten.
    fn segments(c: &mut Cpu, r: &mut Rng, at: u32, n: u32) {
        let ordered = r.next_u32() % 4 != 0;
        for s in 0..n {
            let seg = at + SEGMENT_STRIDE * s;
            for k in 0..4 {
                let v = small_f(r);
                put32(c, seg + 4 * k, v);
            }
            let (start, end) = if ordered {
                (BOUNDS[s as usize], BOUNDS[s as usize + 1])
            } else {
                (pick(r, &BOUNDS), pick(r, &BOUNDS))
            };
            let (mut start, mut end) = (start.to_bits(), end.to_bits());
            if r.next_u32() % 10 == 0 {
                start = r.edge_f32();
            }
            if r.next_u32() % 10 == 0 {
                end = r.edge_f32();
            }
            put32(c, seg + SEGMENT_START, start);
            put32(c, seg + SEGMENT_END, end);
        }
    }

    // The index of the first of `n` segments at `at` that holds `time`, if any.
    fn hit_index(c: &mut Cpu, at: u32, n: i32, time: u32) -> Option<i32> {
        (0..n).find(|&s| {
            let seg = at + SEGMENT_STRIDE * s as u32;
            let start = FpuF32(c.bus.read32(seg + SEGMENT_START));
            let end = FpuF32(c.bus.read32(seg + SEGMENT_END));
            start.le(FpuF32(time)) && FpuF32(time).lt(end)
        })
    }

    // A cursor word for a channel of `n` segments whose segment `hit` holds the time: the hit
    // itself (the cached segment), the one before it (the key search's next-segment step), the
    // extremes (the product `index * 0x18` wraps to zero or `-0x18`), or a value from three
    // below to one above the range.
    fn cursor_for(r: &mut Rng, n: i32, hit: Option<i32>) -> u32 {
        match (r.next_u32() % 8, hit) {
            (0..=1, Some(h)) => h as u32,
            (2..=3, Some(h)) => h.wrapping_sub(1) as u32,
            (4, _) => pick(r, &[i32::MAX, i32::MIN, -1, 0]) as u32,
            _ => (r.next_u32() % (n.max(0) as u32 + 5)).wrapping_sub(3),
        }
    }

    // The evaluation scene for `time`: the info (random words, so the outputs a clear mask bit
    // leaves, the vtable and the matrix are junk), the action 0 the info points to and the
    // action 1 a callee may switch to (each with a mask and the array of channel pointers, the
    // second array starting five channels on), 16 channels with their segments (random junk
    // around the pools for the keys outside the range), and a cursor for every channel.
    fn eval_scene(c: &mut Cpu, r: &mut Rng, time: u32) {
        fill(c, r, INFO, INFO_SIZE / 4);
        put32(c, INFO + INFO_ACTION, ACTIONS[0]);
        for (k, action) in ACTIONS.into_iter().enumerate() {
            fill(c, r, action, 0x40 / 4);
            let mask = if r.next_u32() % 2 == 0 {
                r.next_u32()
            } else {
                pick(r, &MASKS)
            };
            put32(c, action + ACTION_MASK, mask);
            put32(c, action + ACTION_CHANNELS, PTRS[k]);
            for i in 0..16 {
                put32(c, PTRS[k] + 4 * i, chan((i + 5 * k as u32) % 16));
            }
        }
        fill(c, r, SEGMENTS - 0x100, 0x1100 / 4);
        for j in 0..16 {
            let n = pick(r, &COUNTS);
            put32(c, chan(j) + CHANNEL_COUNT, n as u32);
            put32(c, chan(j) + CHANNEL_SEGMENTS, pool(j));
            segments(c, r, pool(j), n.clamp(0, 8) as u32);
            let hit = hit_index(c, pool(j), n, time);
            let cursor = cursor_for(r, n, hit);
            put32(c, INFO + 4 * j, cursor);
        }
    }

    // What a callee (the key search) may change under `Evaluate`: the action the info points to
    // (the mask is read again for every bit, the channel pointer array only once), the mask, the
    // array of the other action (ignored), a later cursor word, a channel's segment array, a
    // coefficient of a segment.
    fn eval_mutation(c: &mut Cpu, r: &mut Rng) {
        match r.next_u32() % 6 {
            0 => mutate(c, ID_FIND, INFO + INFO_ACTION, ACTIONS[1]),
            1 => {
                let mask = if r.next_u32() % 2 == 0 {
                    r.next_u32()
                } else {
                    pick(r, &MASKS)
                };
                mutate(c, ID_FIND, ACTIONS[0] + ACTION_MASK, mask);
            }
            2 => mutate(c, ID_FIND, ACTIONS[0] + ACTION_CHANNELS, PTRS[1]),
            3 => {
                let cursor = cursor_for(r, 4, None);
                mutate(c, ID_FIND, INFO + 4 * (r.next_u32() % 16), cursor);
            }
            4 => {
                let j = r.next_u32() % 16;
                mutate(c, ID_FIND, chan(j) + CHANNEL_SEGMENTS, pool((j + 1) % 16));
            }
            _ => {
                let seg = pool(r.next_u32() % 16) + SEGMENT_STRIDE * (r.next_u32() % 8);
                let coefficient = small_f(r);
                mutate(c, ID_FIND, seg + 4 * (r.next_u32() % 4), coefficient);
            }
        }
    }

    // `a0` and the stale argument register a caller leaves.
    fn args(c: &mut Cpu, r: &mut Rng, this: u32) {
        c.g[A0][0] = junk(r, this);
        c.g[A1][0] = word64(r);
    }

    // The outcome of a call: `v0`, `pc`, and, when the function returned, `sp`, `ra`, `f12`
    // and `f13` (the call ABI registers a following call would pass on).
    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0];
                ($f)(c);
                let (v0, pc, sp, ra_now) = (c.g[V0][0], c.pc, c.g[SP][0], c.g[RA][0]);
                put64(c, RESULT, v0);
                put64(c, RESULT + 8, pc as u64);
                if pc == ra as u32 {
                    put64(c, RESULT + 0x10, sp);
                    put64(c, RESULT + 0x18, ra_now);
                    let (f12, f13) = (c.f[12], c.f[13]);
                    put32(c, RESULT + 0x20, f12);
                    put32(c, RESULT + 0x24, f13);
                }
            }
        };
    }

    // [`wrapped!`] for the void functions: `v0` is not a result there, so it is not stored.
    macro_rules! wrapped_void {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0];
                ($f)(c);
                let (pc, sp, ra_now) = (c.pc, c.g[SP][0], c.g[RA][0]);
                put64(c, RESULT + 8, pc as u64);
                if pc == ra as u32 {
                    put64(c, RESULT + 0x10, sp);
                    put64(c, RESULT + 0x18, ra_now);
                    let (f12, f13) = (c.f[12], c.f[13]);
                    put32(c, RESULT + 0x20, f12);
                    put32(c, RESULT + 0x24, f13);
                }
            }
        };
    }

    // A scrambled machine at `entry`, no fake unwinding unless the fixture arms one, then `fix`.
    fn run(
        entry: u32,
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        run_mapped(entry, old, typed, fakes::kernel_map, fix)
    }

    // [`run`] with the old body's calls mapped by `map`.
    fn run_mapped(
        entry: u32,
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        map: fakes::MapFn,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                put32(c, UNWIND_AT, u32::MAX);
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    // --- IntersectInfo_FindKeySegment. -----------------------------------------------------------

    wrapped!(old_find, ssx3_ee::s11::f_00351a80__generated);
    wrapped!(typed_find, a_intersect_info_find_key_segment);

    // Branches: the segment after the cursor holds the time (answered without the scan: the
    // cursor word is the hit's index); it does not (the cursor one before the hit gives the
    // step, a cursor below the range, at the end of it or wrapped by the product gives other
    // segments and the junk beyond the range) or the index is not below the count: the cursor is
    // cleared and the scan walks from the first segment (a count of zero, one or a negative one
    // answers the entry pointer at once; the scan stops at the first segment whose end is above
    // the time, else at the last one). The times and the bounds include edge floats (the PS2
    // total order of the compares), the counts none, one, a few, the pool's size and negative.
    // `a0` and `a1` have a
    // random upper half one seed in four, the answer is the whole `v0`; the cursor and count
    // words are compared through the RAM, `f12` and `f13` through the wrapper.
    #[test]
    fn intersect_info_find_key_segment_boundary() {
        run(0x0035_1a80, old_find, typed_find, &|c, r, _| {
            let n = pick(r, &COUNTS);
            let time = time_f(r);
            fill(c, r, SEG - 0x100, 0x200 / 4);
            segments(c, r, SEG, n.clamp(0, 8) as u32);
            put32(c, CH + CHANNEL_COUNT, n as u32);
            put32(c, CH + CHANNEL_SEGMENTS, SEG);
            let hit = hit_index(c, SEG, n, time);
            // The cursor word is never the count word (a typed cursor cannot alias one).
            let _ = r.next_u32();
            let cursor = CUR;
            let value = cursor_for(r, n, hit);
            put32(c, cursor, value);
            c.f[12] = time;
            c.g[A0][0] = junk(r, CH);
            c.g[A1][0] = junk(r, cursor);
        });
    }

    // --- IntersectInfo_Evaluate. -----------------------------------------------------------------

    wrapped_void!(old_eval, ssx3_ee::s11::f_00351538__generated);
    wrapped_void!(typed_eval, a_intersect_info_evaluate);

    // Branches: the 16 mask bits (masks 0, all, the top bit, the bottom bit, alternating,
    // random with the upper half set: set bits take the next channel and cursor, clear bits
    // neither, every bit advances the output and leaves the old output of a clear one); the
    // cached segment of the cursor holds the time (no call); it does not (the key search, the
    // real one or on half of the seeds the fake answering whole addresses, with the whole `a0`
    // as the first cursor, `f12 = time` and the clobbered `f13` of the previous call in the log),
    // for cursors that are the hit, one before it, in range, outside it and wrapped by the
    // product; the cubic evaluated from the segment the call answers; one seed in two the fake
    // changes something the old body reads again after the call: the action the info points to
    // (mask re-read, channel array not), the mask, the other action's array (ignored), a later
    // cursor word, a channel's segment array, a segment coefficient; on one armed seed in four
    // the key search unwinds. `f12` is compared at the return (the time or what a callee left).
    #[test]
    fn intersect_info_evaluate_boundary() {
        run(0x0035_1538, old_eval, typed_eval, &|c, r, _| {
            let time = time_f(r);
            eval_scene(c, r, time);
            arm_random(c, r, &[ID_FIND], &[]);
            find_script(c, r);
            if r.next_u32() % 2 == 0 {
                eval_mutation(c, r);
            }
            c.f[12] = time;
            args(c, r, INFO);
        });
    }

    // --- IntersectInfo_EvaluateMatrix. -----------------------------------------------------------

    wrapped_void!(old_matrix, ssx3_ee::s11::f_00351800__generated);
    wrapped_void!(typed_matrix, a_intersect_info_evaluate_matrix);

    // The game image (the old body's real `Math_SinCos` needs its constants, and the
    // degrees-to-radians one), the evaluation scene, a small-float translation and a rotation in degrees (an edge
    // float one time in six); the constant is replaced by a small float one seed in four.
    fn matrix_scene(c: &mut Cpu, r: &mut Rng) -> u32 {
        elf_image(c);
        let time = time_f(r);
        eval_scene(c, r, time);
        for lane in 0..3 {
            let v = small_f(r);
            put32(c, INFO + INFO_OUT + 4 * lane, v);
        }
        for lane in 0..3 {
            let v = if r.next_u32() % 6 == 0 {
                r.edge_f32()
            } else {
                pick(r, &ANGLES).to_bits()
            };
            put32(c, INFO + INFO_ROTATION + 4 * lane, v);
        }
        if r.next_u32() % 4 == 0 {
            let k = small_f(r);
            put32(c, GP_BASE - LIT_DEG_TO_RAD, k);
        }
        time
    }

    // The old body's calls of the real `Math_SinCos` leaf are not compared: the typed body calls
    // the pure core, which `Math_SinCos`'s own boundary covers.
    fn drop_sin_cos(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == SIN_COS {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    // Branches: the evaluation first (the real one, with the real key search or the fake, or on
    // half of the seeds the fake, with `a0` whole and `f12 = time`); then the real old
    // `Math_SinCos` leaf for the three axes (the typed side: the pure core) with the negated
    // angle times the constant of each axis, rotation edge floats and a replaced constant
    // included, so the typed matrix rows must match the old rows from the real sines and cosines
    // in the old operation order, the translation copied and `1.0`, the zero lanes, `f12` and
    // `f13` left as the old body did. One seed in four the evaluation or the key search it calls
    // changes what the old body reads after it (any of the translation, the rotation and the
    // constant: all of them are read after the evaluation); on one armed seed in four the
    // evaluation (fake) or a key search it makes (fake) unwinds.
    #[test]
    fn intersect_info_evaluate_matrix_boundary() {
        run_mapped(
            0x0035_1800,
            old_matrix,
            typed_matrix,
            drop_sin_cos,
            &|c, r, _| {
                let time = matrix_scene(c, r);
                arm_random(c, r, &[ID_EVAL, ID_FIND], &[]);
                script(c, r, ID_EVAL);
                find_script(c, r);
                if r.next_u32() % 4 == 0 {
                    let target = pick(
                        r,
                        &[
                            INFO + INFO_OUT,
                            INFO + INFO_OUT + 4,
                            INFO + INFO_OUT + 8,
                            INFO + INFO_ROTATION,
                            INFO + INFO_ROTATION + 4,
                            INFO + INFO_ROTATION + 8,
                            GP_BASE - LIT_DEG_TO_RAD,
                        ],
                    );
                    let value = small_f(r);
                    let id = if r.next_u32() % 2 == 0 {
                        ID_EVAL
                    } else {
                        ID_FIND
                    };
                    mutate(c, id, target, value);
                }
                c.f[12] = time;
                args(c, r, INFO);
            },
        );
    }

    // --- AnimCombo_v52. --------------------------------------------------------------------------

    wrapped_void!(old_combo, ssx3_ee::s11::f_00359140__generated);
    wrapped_void!(typed_combo, a_anim_combo_v52);

    // The combo (random words, the three flag bytes zero or non-zero independently, the item
    // array missing one seed in six), two instances (the second reachable only through a change
    // made by a callee) with their models (counts none, one, a few, eight, negative), 8 parts
    // each with their infos (the active word zero on half of them), items and matrices.
    fn combo_scene(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, COMBO, COMBO_SIZE / 4);
        for off in [COMBO_FLAG_14, COMBO_FLAG_15, COMBO_FLAG_17] {
            let v = pick(r, &[0u8, 0, 1, 0x80, 0xff]);
            c.bus.write8(COMBO + off, v);
        }
        let items = if r.next_u32() % 6 == 0 { 0 } else { ITEMS[0] };
        put32(c, COMBO + COMBO_ITEMS, items);
        put32(c, COMBO + COMBO_MATRICES, MTXS[0]);
        put32(c, COMBO + COMBO_INSTANCE, INSTS[0]);
        for k in 0..2 {
            put32(c, INSTS[k] + INSTANCE_MODEL, MODELS[k]);
            let n = pick(r, &COUNTS);
            put32(c, MODELS[k] + MODEL_COUNT, n as u32);
            put32(c, MODELS[k] + MODEL_PARTS, PARTS[k]);
            for p in 0..8 {
                let part = PARTS[k] + PART_STRIDE * p;
                let info = INFOS + 0x40 * (8 * k as u32 + p);
                fill(c, r, part, 4);
                put32(c, part + PART_INFO, info);
                fill(c, r, info, 0x10);
                let active = if r.next_u32() % 2 == 0 {
                    0
                } else {
                    pick(r, &ACTIVE)
                };
                put32(c, info + PART_ACTIVE, active);
            }
            fill(c, r, ITEMS[k], 8 * ITEM_STRIDE / 4);
            fill(c, r, MTXS[k], 8 * 0x40 / 4);
        }
    }

    // What a callee may change under the combo: after the object update, the item array, the
    // flag bytes (all three, as one word) and the instance; during a matrix product, the item
    // array, the matrix array (both read again for every part), the model's count (shrinking,
    // growing, zero, negative: read again after every part), a later part's active word, a later
    // part's info pointer, and, ignored after the first read, the model's part array, the
    // instance's model and the combo's instance.
    fn combo_mutation(c: &mut Cpu, r: &mut Rng) {
        match r.next_u32() % 12 {
            0 => {
                let items = pick(r, &[0, ITEMS[1]]);
                mutate(c, ID_ANIM_OBJECT, COMBO + COMBO_ITEMS, items);
            }
            1 => {
                let flags = pick(r, &[0, 0x0001_0101, 0x0100_0000, 0x0000_0100, 0x0100_0001]);
                mutate(c, ID_ANIM_OBJECT, COMBO + COMBO_FLAG_14, flags);
            }
            2 => mutate(c, ID_ANIM_OBJECT, COMBO + COMBO_INSTANCE, INSTS[1]),
            3 => mutate(c, ID_MUL, COMBO + COMBO_ITEMS, ITEMS[1]),
            4 => mutate(c, ID_MUL, COMBO + COMBO_MATRICES, MTXS[1]),
            5 => {
                let n = pick(r, &COUNTS);
                mutate(c, ID_MUL, MODELS[0] + MODEL_COUNT, n as u32);
            }
            6 => {
                let active = pick(r, &[0, 1]);
                let info = INFOS + 0x40 * (r.next_u32() % 8);
                mutate(c, ID_MUL, info + PART_ACTIVE, active);
            }
            7 => {
                let part = PARTS[0] + PART_STRIDE * (r.next_u32() % 8);
                let info = INFOS + 0x40 * (8 + r.next_u32() % 8);
                mutate(c, ID_MUL, part + PART_INFO, info);
            }
            8 => mutate(c, ID_MUL, MODELS[0] + MODEL_PARTS, PARTS[1]),
            9 => mutate(c, ID_MUL, INSTS[0] + INSTANCE_MODEL, MODELS[1]),
            10 => mutate(c, ID_MUL, COMBO + COMBO_INSTANCE, INSTS[1]),
            _ => {}
        }
    }

    // Branches: the embedded object updated first (`this + 0x34`, `a0` only; always the fake: the
    // real update rebuilds the animation); no item array: nothing else; flag 0x14 set, or 0x17
    // and 0x15 both set: the parts are walked, else nothing (the flags are independent, 0x80 and
    // 0xff count as set); a model with no parts or a negative count; the part loop with active
    // and inactive infos (the item index and the matrix index advance by the active ones only,
    // `0xd0` and `0x40` bytes), the product through the real leaf or on half of the seeds the
    // fake (the whole item and matrix addresses in the log); one seed in two a callee changes
    // what the old body reads again, or must not (see `combo_mutation`); on one armed seed in
    // four the callee called at index 0..3 unwinds. `a0` has a random upper half one seed in
    // four.
    #[test]
    fn anim_combo_v52_boundary() {
        run(0x0035_9140, old_combo, typed_combo, &|c, r, _| {
            combo_scene(c, r);
            arm_random(c, r, &[ID_MUL], &[ID_ANIM_OBJECT]);
            script(c, r, ID_ANIM_OBJECT);
            script(c, r, ID_MUL);
            if r.next_u32() % 2 == 0 {
                combo_mutation(c, r);
            }
            args(c, r, COMBO);
        });
    }
}
