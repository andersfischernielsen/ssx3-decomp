//! `bxstringctor_3` (bx), native (`docs/plans/single-loop.md`, cluster n29, list
//! `list-n29-bx-bxstringctor-3`): path range queries, path playback, path data loading and
//! parsing, the net-event destructors, the private-message destructor and the two setup-man
//! message builders.
//!
//! Guest layouts stay where remaining register-level readers see them: the range list and its
//! 16-byte records, the track/path records (`+8` count, `+0xc/+0x10/+0x14` start, `+0x18`
//! segments), the `cPath` record (`+0` count2, `+4` items2, `+8` count1, `+0xc` vecA, `+0x18`
//! items1, `+0x1c` vecB, `+0x28` vecC, `+0x34` vtable), `PathData` (`+0`/`+4` startpoints,
//! `+0x8`/`+0xc` AI paths, `+0x10`/`+0x14` track paths, `+0x48` file buffer, `+0x4c` loaded
//! flag), the message objects/list at `gp-0xc8`, and the private-message strings.
//!
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes (same-unit calls included), so the call logs match the generated
//! bodies'. `Path_Read` folds its internal `PathData_ReadInt` copies natively (raw 4-byte reads
//! from the stream); the boundary test maps those old call records out (`Map::Drop`) and the
//! remaining virtual/item calls stay address calls. `Path_GetPointAtDistance` runs its VU0
//! multiply/add on [`VuF32`] and its distance subtraction/compare on [`FpuF32`], in the old
//! operation order; `Path_QueryEvents`/`Path_HasEventInRange` compare on [`FpuF32`]. The
//! near-path searches keep their distance arrays in Rust `Vec`s instead of the guest stack, read
//! the point once and ask `path_bounds_distance_value` directly (`_at` entries take the point by
//! value for typed callers); `Path_QueryEvents` and `Path_GetPointAtDistance` have owned value
//! cores (`path_query_events_value`, `path_get_point_at_distance_value`) and no event back-edges.
//! The parser/loader's dead stack `header` word is a word lent to `PathData_ReadInt` for that one
//! call (`scratch::lend`).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the
//! `mult` LO/HI leftovers of `PathData_GetTrackPath`/`FindNearTrackPaths`, VU0/FPU register and
//! condition-bit leftovers, event back-edge timing (native code charges no cycles, so the 60 Hz
//! fixtures never make an event due), and stale argument registers for callees that ignore
//! them. Kernel services: none.

use crate::abi::set_ret;
use crate::bxstringctor_2::path_bounds_distance_value;
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_game_base::abi::arg64;
#[cfg(test)]
use ssx3_game_base::abi::farg;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{read_ai_path, read_path, with_path};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEM_MAN_FREE: u32 = 0x0031_7e98;
const MEM_MAN_ALLOC: u32 = 0x0031_7d70;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const CBXSTRING_DTOR: u32 = 0x0031_8260;
const EA_LOAD_DECOMP: u32 = 0x003e_22f0;
const SET_LOCAL_CHARACTER: u32 = 0x0026_4cf0;
const NET_EVENT_DTOR: u32 = 0x0026_7e18;
const PATH_DATA_READ_INT: u32 = 0x0026_ba68;
const PATH_DATA_READ_VEC3: u32 = 0x0026_ba48;
const PATH_READ_SEGMENT: u32 = 0x0026_a338;
const PATH_READ_EVENT: u32 = 0x0026_a378;
#[cfg(test)]
const PATH_BOUNDS_DISTANCE: u32 = 0x0026_a9b0;
const PATH_DATA_READ_AI_PATHS: u32 = 0x0026_b410;
const PATH_DATA_READ_TRACK_PATHS: u32 = 0x0026_b310;
const PATH_DATA_READ_FLOAT_INT_PAIRS: u32 = 0x0026_b7d8;
const PATH_DATA_READ_MARKERS: u32 = 0x0026_b880;
const PATH_DATA_LOAD_FILE: u32 = 0x0026_ada8;
const PATH_DATA_PARSE: u32 = 0x0026_adf0;

// --- Guest data and offsets. -------------------------------------------------------------------

/// Range list `{int count; Range* items}` (16-byte range `{u32,u32,float min,float max}`).
const RANGE_MIN: u32 = 0x08;
const RANGE_MAX: u32 = 0x0c;
const RANGE_SIZE: u32 = 0x10;
const RANGE_TYPE: u32 = 0x00;
const EVENT_TYPE_START: u32 = 0x12;
const EVENT_TYPE_END: u32 = 0x14;

/// The path's segments (`tPathNode`, in the path file's data).
const SEG_DIR_X: u32 = 0x00;
const SEG_DIR_Y: u32 = 0x04;
const SEG_DIR_Z: u32 = 0x08;
const SEG_LEN: u32 = 0x0c;

/// `PathData` fields.
const PATH_DATA_START_COUNT: u32 = 0x00;
const PATH_DATA_AI_COUNT: u32 = 0x08;
const PATH_DATA_AI_PATHS: u32 = 0x0c;
const PATH_DATA_TRACK_COUNT: u32 = 0x10;
const PATH_DATA_TRACK_PATHS: u32 = 0x14;
const PATH_DATA_FILE_BUFFER: u32 = 0x48;
const PATH_DATA_FILE_LOADED: u32 = 0x4c;

/// The strides of the `cAIPath`/`cTrackPath` arrays.
const AI_PATH_STRIDE: u32 = 0x40;
const TRACK_PATH_STRIDE: u32 = 0x3c;
const GP_AI_FAR: u32 = 0x4a4c;
const GP_AI_USED: u32 = 0x4a48;
const GP_TRACK_TAKEN: u32 = 0x4a44;
const GP_TRACK_TAKEN_2: u32 = 0x4a40;

/// The `cPath` vtable slots `Path_Read` calls (the vtable word is `PathCore::vtable`).
const PATH_VT_SLOT3: u32 = 0x18;
const PATH_VT_SLOT4: u32 = 0x20;

/// `cPrivateMessage`: vtable at `+0xc`, three `cBXString`s at `+8`, `+4`, `+0`.
const PRIVATE_MESSAGE_VTABLE: u32 = 0x0c;
const PRIVATE_MESSAGE_VTABLE_VALUE: u32 = 0x0046_d8c0;
const PRIVATE_MESSAGE_DTOR_FLAGS: u64 = 2;

/// `cSetupMan` message builders: `*(gp-0xc8)` list, its `+0xf0` head, message and node sizes.
const SETUP_MAN_GP_LIST: u32 = 0xc8;
const SETUP_MAN_LIST_HEAD: u32 = 0xf0;
const MESSAGE_SIZE: u64 = 0x8;
const MESSAGE_TAG: u64 = 0x0048_0488;
const MESSAGE_VTABLE: u32 = 0x0048_12b0;
const NODE_SIZE: u64 = 0xc;
const NODE_TAG: u64 = 0x0048_04a8;
const ALLOC_FLAGS: u64 = 0x2000_0000;
const MESSAGE_TYPE_1: u64 = 0xf3;
const MESSAGE_TYPE_3: u64 = 0xf4;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd_raw(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// Snapshot 16 bytes and store them (the old `ldl`/`ldr` + `sdl`/`sdr` copy; tolerates
/// unaligned pointers and overlapping source/destination).
fn copy16(c: &mut Cpu, src: u32, dst: u32) {
    let mut bytes = [0u8; 16];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.bus.read8(src.wrapping_add(i as u32));
    }
    for (i, b) in bytes.into_iter().enumerate() {
        c.bus.write8(dst.wrapping_add(i as u32), b);
    }
}

/// Raw little-endian 4-byte word from an arbitrary (possibly unaligned) address, as the old
/// `PathData_ReadInt` memcpy followed by an EE `lw` reads it.
pub(crate) fn load_raw_u32(c: &mut Cpu, addr: u32) -> u32 {
    let mut v = 0u32;
    for i in 0..4u32 {
        v |= (c.bus.read8(addr.wrapping_add(i)) as u32) << (8 * i);
    }
    v
}

/// The three coordinates of the point at `p`.
fn read_point(c: &mut Cpu, p: u32) -> [f32; 3] {
    [0, 4, 8].map(|o| f32::from_bits(rd_raw(c, p.wrapping_add(o))))
}

/// The VU0 `vmul` by a broadcast scalar followed by `vadd` into `pos`.
fn vu_scale_add(pos: [VuF32; 4], dir: [VuF32; 4], scalar: VuF32) -> [VuF32; 4] {
    let scaled = [
        dir[0] * scalar,
        dir[1] * scalar,
        dir[2] * scalar,
        dir[3] * scalar,
    ];
    [
        pos[0] + scaled[0],
        pos[1] + scaled[1],
        pos[2] + scaled[2],
        pos[3] + scaled[3],
    ]
}

// --- Path_QueryEvents (0x0026aa80). ------------------------------------------------------------

/// `int Path_QueryEvents(const RangeList* list, Range* out, int max, float lo, float hi)`
/// (0x26aa80): copy the ranges overlapping `[lo, hi]` into `out` (16 bytes each), stopping when
/// the sign-extended copy count equals the whole 64-bit `max`, and return the number copied
/// (0 when `hi < lo` or the count is not positive). Re-reads the list count and item pointer at
/// the old points so an aliasing `out` behaves the same.
pub fn path_query_events(
    c: &mut Cpu,
    list: u32,
    out: u32,
    max_full: u64,
    lo: FpuF32,
    hi: FpuF32,
) -> u32 {
    // `out` is usually the rider's own `path_events_cur`: up to `max` records of 0x10 bytes.
    let len = (max_full as i32).max(0) as u32 * 0x10;
    c.lend_span(out, len, |c| query_events(c, list, out, max_full, lo, hi))
}

fn query_events(c: &mut Cpu, list: u32, out: u32, max_full: u64, lo: FpuF32, hi: FpuF32) -> u32 {
    let mut out_cur = out;
    query_events_with(c, list, max_full, lo, hi, |c, item| {
        copy16(c, item, out_cur);
        out_cur = out_cur.wrapping_add(RANGE_SIZE);
    })
}

/// The owned core of `Path_QueryEvents`: the overlapping records as `[type, value, lo, hi]`
/// words (what the adapter copies into the caller's buffer), at most `max` of them. Pure: it
/// writes nothing, so (unlike the adapter) it has no aliasing between the list and an output.
pub fn path_query_events_value(
    c: &mut Cpu,
    list: u32,
    max_full: u64,
    lo: FpuF32,
    hi: FpuF32,
) -> Vec<[u32; 4]> {
    let mut records = Vec::new();
    query_events_with(c, list, max_full, lo, hi, |c, item| {
        records.push([
            rd_raw(c, item),
            rd_raw(c, item.wrapping_add(4)),
            rd_raw(c, item.wrapping_add(RANGE_MIN)),
            rd_raw(c, item.wrapping_add(RANGE_MAX)),
        ]);
    });
    records
}

/// `cPath::NumEvents`, sign-extended like the old `lw`.
fn event_count(c: &mut Cpu, path: u32) -> u64 {
    sx(read_path(c, path, |p| p.num_events) as u32)
}

/// `cPath::Events`: the `tPathEventNode`s (16-byte records in the path file's data).
fn event_items(c: &mut Cpu, path: u32) -> u32 {
    read_path(c, path, |p| p.events)
}

/// The scan of `Path_QueryEvents`; `emit(c, item)` takes each overlapping record in order, at
/// the point the old body copied it.
fn query_events_with(
    c: &mut Cpu,
    list: u32,
    max_full: u64,
    lo: FpuF32,
    hi: FpuF32,
    mut emit: impl FnMut(&mut Cpu, u32),
) -> u32 {
    if hi.lt(lo) {
        return 0;
    }
    let count0 = event_count(c, list);
    if (count0 as i64) <= 0 {
        return 0;
    }
    let mut i: u32 = 0;
    let mut copied: u32 = 0;
    let mut items = event_items(c, list);
    let mut count = count0;
    loop {
        let item = items.wrapping_add(i.wrapping_shl(4));
        let min = FpuF32(rd_raw(c, item.wrapping_add(RANGE_MIN)));
        let mut skip = hi.lt(min);
        if !skip {
            let max = FpuF32(rd_raw(c, item.wrapping_add(RANGE_MAX)));
            skip = max.lt(lo);
        }
        let mut finished = false;
        if skip {
            count = event_count(c, list);
        } else {
            emit(c, item);
            copied = copied.wrapping_add(1);
            if sx(copied) == max_full {
                finished = true;
            } else {
                count = event_count(c, list);
            }
        }
        if finished {
            break;
        }
        i = i.wrapping_add(1);
        if !((sx(i) as i64) < (count as i64)) {
            break;
        }
        items = event_items(c, list);
    }
    copied
}

// --- Path_GetPointAtDistance (0x0026ab20). ----------------------------------------------------

/// `Vec4 Path_GetPointAtDistance(Vec4* out, const Track* track, int* in_range, float t)`
/// (0x26ab20): start at the track start point (w = 1), mark `*in_range = 1` when the pointer
/// is non-null, walk the segments subtracting each length from `t` and advancing the point by
/// `dir * len`, then store `pos + dir * t` (or the built point at the end, clearing
/// `*in_range`) into `out` and return the whole incoming `out` pointer. VU0 multiply/add and
/// FPU subtract/compare run in the old operation order.
pub fn path_get_point_at_distance(
    c: &mut Cpu,
    out_full: u64,
    track: u32,
    in_range_full: u64,
    t: FpuF32,
) -> u64 {
    let pos = point_at_distance_with(c, track, t, |c, v| {
        if in_range_full != 0 {
            wr32(c, in_range_full as u32, v);
        }
    });
    let bits = (pos[0].0 as u128)
        | (pos[1].0 as u128) << 32
        | (pos[2].0 as u128) << 64
        | (pos[3].0 as u128) << 96;
    c.bus.write128(out_full as u32, bits);
    out_full
}

/// The owned core of `Path_GetPointAtDistance`: the point at distance `t` along the track, and
/// whether `t` lies on it (the old `*in_range`). Pure: it writes nothing.
pub fn path_get_point_at_distance_value(c: &mut Cpu, track: u32, t: FpuF32) -> ([f32; 4], bool) {
    let mut in_range = false;
    let pos = point_at_distance_with(c, track, t, |_, v| in_range = v != 0);
    (pos.map(|w| f32::from_bits(w.0)), in_range)
}

/// The walk of `Path_GetPointAtDistance`; `mark(c, v)` takes the in-range flag at the two
/// points the old body stored it (1 before the walk, 0 when it runs past the last segment).
fn point_at_distance_with(
    c: &mut Cpu,
    track: u32,
    t: FpuF32,
    mut mark: impl FnMut(&mut Cpu, u32),
) -> [VuF32; 4] {
    let start = read_path(c, track, |p| p.start);
    let mut pos = [
        VuF32(start[0].to_bits()),
        VuF32(start[1].to_bits()),
        VuF32(start[2].to_bits()),
        VuF32(0x3f80_0000),
    ];
    mark(c, 1);
    let mut index: u32 = 0;
    let mut segments = read_path(c, track, |p| p.nodes);
    let mut t = t;
    loop {
        let offset = sx(index.wrapping_shl(4)) as u32;
        let count = sx(read_path(c, track, |p| p.num_nodes) as u32);
        let past = sx(index) == count;
        let seg = segments.wrapping_add(offset);
        if past {
            mark(c, 0);
            break;
        }
        let len = FpuF32(rd_raw(c, seg.wrapping_add(SEG_LEN)));
        if t.lt(len) {
            let dir = [
                VuF32(rd_raw(c, seg.wrapping_add(SEG_DIR_X))),
                VuF32(rd_raw(c, seg.wrapping_add(SEG_DIR_Y))),
                VuF32(rd_raw(c, seg.wrapping_add(SEG_DIR_Z))),
                VuF32(0),
            ];
            pos = vu_scale_add(pos, dir, VuF32(t.0));
            break;
        }
        t = t - len;
        let dir = [
            VuF32(rd_raw(c, seg.wrapping_add(SEG_DIR_X))),
            VuF32(rd_raw(c, seg.wrapping_add(SEG_DIR_Y))),
            VuF32(rd_raw(c, seg.wrapping_add(SEG_DIR_Z))),
            VuF32(0),
        ];
        pos = vu_scale_add(pos, dir, VuF32(len.0));
        index = index.wrapping_add(1);
        segments = read_path(c, track, |p| p.nodes);
    }
    pos
}

// --- Path_HasEventInRange (0x0026ac88). -------------------------------------------------------

/// `int Path_HasEventInRange(const RangeList* list, float lo, float hi)` (0x26ac88): 1 when a
/// range overlaps `[lo, hi]` and its type is 0x12 or 0x14, else 0. Count and item pointer are
/// read like the old body (the item pointer advances by 16 bytes).
pub fn path_has_event_in_range(c: &mut Cpu, list: u32, lo: FpuF32, hi: FpuF32) -> u32 {
    let count = event_count(c, list);
    if (count as i64) <= 0 {
        return 0;
    }
    let mut checked: u32 = 0;
    let mut item = event_items(c, list);
    loop {
        let start = FpuF32(rd_raw(c, item.wrapping_add(RANGE_MIN)));
        if !hi.lt(start) {
            let end = FpuF32(rd_raw(c, item.wrapping_add(RANGE_MAX)));
            if !end.lt(lo) {
                let ty = c.lw(item.wrapping_add(RANGE_TYPE)) as u32;
                if ty == EVENT_TYPE_END {
                    return 1;
                }
                checked = checked.wrapping_add(1);
                if ty == EVENT_TYPE_START {
                    return 1;
                }
            } else {
                checked = checked.wrapping_add(1);
            }
        } else {
            checked = checked.wrapping_add(1);
        }
        let more = (sx(checked) as i64) < (count as i64);
        item = item.wrapping_add(RANGE_SIZE);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0026_aca8);
        }
    }
    0
}

// --- PathData_Parse (0x0026adf0). --------------------------------------------------------------

/// `void PathData_Parse(PathData* self)` (0x26adf0): clear the three counts, then read the
/// header int and the AI paths, track paths, float/int pairs and markers sections in turn,
/// advancing the cursor by each section's returned size. The dead header word is lent to
/// `PathData_ReadInt` for that one call.
pub fn path_data_parse(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let buffer = c.lw(this.wrapping_add(PATH_DATA_FILE_BUFFER));
    wr32(c, this.wrapping_add(PATH_DATA_AI_COUNT), 0);
    wr32(c, this.wrapping_add(PATH_DATA_TRACK_COUNT), 0);
    wr32(c, this.wrapping_add(PATH_DATA_START_COUNT), 0);
    let mut cursor = sx((buffer as u32).wrapping_add(4));
    // The header int nobody reads, lent to `PathData_ReadInt`, which fills it.
    lend(c, 0x10, |c, header| {
        call_full(
            c,
            PATH_DATA_READ_INT,
            [sx(header), buffer, 0, 0, 0, 0, 0, 0],
        )
    })?;
    let ai = call_full(
        c,
        PATH_DATA_READ_AI_PATHS,
        [this_full, cursor, 0, 0, 0, 0, 0, 0],
    )?;
    cursor = sx((cursor as u32).wrapping_add(ai as u32));
    let track = call_full(
        c,
        PATH_DATA_READ_TRACK_PATHS,
        [this_full, cursor, 0, 0, 0, 0, 0, 0],
    )?;
    cursor = sx((cursor as u32).wrapping_add(track as u32));
    let pairs = call_full(
        c,
        PATH_DATA_READ_FLOAT_INT_PAIRS,
        [this_full, cursor, 0, 0, 0, 0, 0, 0],
    )?;
    let markers_cursor = sx((cursor as u32).wrapping_add(pairs as u32));
    call_full(
        c,
        PATH_DATA_READ_MARKERS,
        [this_full, markers_cursor, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- PathData_Free (0x0026af00). ---------------------------------------------------------------

/// `void PathData_Free(PathData* d)` (0x26af00): free the AI-path array (`+0xc`), the track-path
/// array (`+0x14`) and the file buffer (`+0x48` when `+0x4c` is set), clearing `+0xc`, `+0x14`,
/// `+0x4c` and `+0x48` at the old points.
pub fn path_data_free(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let ai = c.lw(this.wrapping_add(PATH_DATA_AI_PATHS));
    if ai != 0 {
        call_full(c, MEM_MAN_FREE, [ai, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let track = c.lw(this.wrapping_add(PATH_DATA_TRACK_PATHS));
    wr32(c, this.wrapping_add(PATH_DATA_AI_PATHS), 0);
    if track != 0 {
        call_full(c, MEM_MAN_FREE, [track, 0, 0, 0, 0, 0, 0, 0])?;
    }
    wr32(c, this.wrapping_add(PATH_DATA_TRACK_PATHS), 0);
    let buffer = c.lw(this.wrapping_add(PATH_DATA_FILE_BUFFER));
    if buffer != 0 {
        let loaded = c.lw(this.wrapping_add(PATH_DATA_FILE_LOADED));
        if loaded != 0 {
            call_full(c, MEM_MAN_FREE, [buffer, 0, 0, 0, 0, 0, 0, 0])?;
        }
    }
    wr32(c, this.wrapping_add(PATH_DATA_FILE_LOADED), 0);
    wr32(c, this.wrapping_add(PATH_DATA_FILE_BUFFER), 0);
    Ok(())
}

// --- PathData_GetTrackPath (0x0026af70). ------------------------------------------------------

/// `cTrackPath* PathData_GetTrackPath(PathData* self, int index)` (0x26af70):
/// `self->track_paths + index * 0x3c` (sign-extended 32-bit arithmetic).
pub fn path_data_get_track_path(c: &mut Cpu, this: u32, index: u32) -> u32 {
    let base = c.lw(this.wrapping_add(PATH_DATA_TRACK_PATHS)) as u32;
    base.wrapping_add(index.wrapping_mul(TRACK_PATH_STRIDE))
}

// --- PathData_GetAIPath (0x0026af88). ---------------------------------------------------------

/// `cAIPath* PathData_GetAIPath(PathData* self, int index)` (0x26af88):
/// `self->ai_paths + (index << 6)`.
pub fn path_data_get_ai_path(c: &mut Cpu, this: u32, index: u32) -> u32 {
    let base = c.lw(this.wrapping_add(PATH_DATA_AI_PATHS)) as u32;
    base.wrapping_add(index.wrapping_shl(6))
}

// --- PathData_FindNearAIPaths (0x0026afb8). ---------------------------------------------------

/// `int PathData_FindNearAIPaths(PathData* d, const Vec3* p, AIPath** out, int max,
/// bool enabledOnly)` (0x26afb8): collect up to `min(count, max)` AI paths. Pass 1 asks
/// `Path_BoundsDistance` for each record (disabled paths become the `gp-0x4a4c` far value when
/// the whole 64-bit `enabledOnly` is nonzero) and takes distance-zero paths in order; pass 2
/// fills the rest by repeated strict-minimum selection (`gp-0x4a48` marks a used record).
/// Limits, counts and indices use the old signed 64-bit comparisons.
pub fn path_data_find_near_ai_paths(
    c: &mut Cpu,
    data: u32,
    point: u32,
    out_full: u64,
    max_full: u64,
    enabled_full: u64,
) -> R<u32> {
    // The point is usually a rider's own position.
    let p = c.peek_at(&[point], |c| read_point(c, point));
    path_data_find_near_ai_paths_at(c, data, p, out_full, max_full, enabled_full)
}

/// `PathData_FindNearAIPaths` for a point given by value (a typed caller passes its rider's
/// `position`): the same passes, each record's distance from [`path_bounds_distance_value`].
pub fn path_data_find_near_ai_paths_at(
    c: &mut Cpu,
    data: u32,
    p: [f32; 3],
    out_full: u64,
    max_full: u64,
    enabled_full: u64,
) -> R<u32> {
    let out = out_full as u32;
    let count_lw = c.lw(data.wrapping_add(PATH_DATA_AI_COUNT));
    let count_i = count_lw as i64;
    let max_i = max_full as i64;
    let limit: u64 = if count_i < max_i { count_lw } else { max_full };
    let mut found: u32 = 0;
    let mut out_cur = out;
    let mut dist: Vec<FpuF32> = Vec::new();
    if count_i > 0 {
        let gp = c.g[GP][0] as u32;
        let far = FpuF32(rd_raw(c, gp.wrapping_sub(GP_AI_FAR)));
        dist = vec![FpuF32::ZERO; count_i as usize];
        let mut i: u32 = 0;
        let mut off: u32 = 0;
        loop {
            let paths = c.lw(data.wrapping_add(PATH_DATA_AI_PATHS)) as u32;
            let record = paths.wrapping_add(off);
            let d = path_bounds_distance_value(c, record, p);
            dist[i as usize] = d;
            if enabled_full != 0 {
                let paths = c.lw(data.wrapping_add(PATH_DATA_AI_PATHS)) as u32;
                let rec = sx(paths.wrapping_add(off));
                let enabled = read_ai_path(c, rec as u32, |p| p.is_reset_path);
                if enabled == 0 {
                    dist[i as usize] = far;
                }
            }
            if dist[i as usize].eq_s(FpuF32::ZERO) {
                let paths = c.lw(data.wrapping_add(PATH_DATA_AI_PATHS)) as u32;
                found = found.wrapping_add(1);
                dist[i as usize] = far;
                let path = sx(paths.wrapping_add(off));
                wr32(c, out_cur, path as u32);
                if sx(found) == limit {
                    break;
                }
                out_cur = out_cur.wrapping_add(4);
            }
            let count_now = c.lw(data.wrapping_add(PATH_DATA_AI_COUNT));
            i = i.wrapping_add(1);
            off = sx(off.wrapping_add(AI_PATH_STRIDE)) as u32;
            let more = (sx(i) as i64) < (count_now as i64);
            if !more {
                break;
            }
        }
    }
    if (sx(found) as i64) < (limit as i64) {
        let gp = c.g[GP][0] as u32;
        let used = FpuF32(rd_raw(c, gp.wrapping_sub(GP_AI_USED)));
        loop {
            let count_now = c.lw(data.wrapping_add(PATH_DATA_AI_COUNT));
            let count_i = count_now as i64;
            let next_found = found.wrapping_add(1);
            let found_off = sx(found.wrapping_shl(2));
            let mut best = dist[0];
            let mut best_idx: u32 = 0;
            if 1i64 < count_i {
                let mut k: u32 = 1;
                loop {
                    let d = dist[k as usize];
                    if d.lt(best) {
                        best = d;
                        best_idx = k;
                    }
                    k = k.wrapping_add(1);
                    if !((sx(k) as i64) < count_i) {
                        break;
                    }
                }
            }
            let paths = c.lw(data.wrapping_add(PATH_DATA_AI_PATHS)) as u32;
            let best_off = sx(best_idx.wrapping_shl(6));
            let out_addr = (found_off as u32).wrapping_add(out);
            let path = sx(paths.wrapping_add(best_off as u32)) as u32;
            wr32(c, out_addr, path);
            found = next_found;
            let more = (sx(found) as i64) < (limit as i64);
            dist[best_idx as usize] = used;
            if !more {
                break;
            }
        }
    }
    Ok(found)
}

// --- PathData_FindNearTrackPaths (0x0026b178). ------------------------------------------------

/// `int PathData_FindNearTrackPaths(PathData* self, const Vec3* pos, TrackPath** out, int max)`
/// (0x26b178): the same two passes over 0x3c-byte track records with `gp-0x4a44`/`gp-0x4a40`
/// taken values and the low word of `pos` as the point of each record's bounds distance.
pub fn path_data_find_near_track_paths(
    c: &mut Cpu,
    data: u32,
    pos_full: u64,
    out_full: u64,
    max_full: u64,
) -> R<u32> {
    // The position is usually a rider's own.
    let pos = pos_full as u32;
    let p = c.peek_at(&[pos], |c| read_point(c, pos));
    path_data_find_near_track_paths_at(c, data, p, out_full, max_full)
}

/// `PathData_FindNearTrackPaths` for a position given by value (a typed caller passes its
/// rider's `position`): the same passes, each record's distance from
/// [`path_bounds_distance_value`].
pub fn path_data_find_near_track_paths_at(
    c: &mut Cpu,
    data: u32,
    p: [f32; 3],
    out_full: u64,
    max_full: u64,
) -> R<u32> {
    let out = out_full as u32;
    let count_lw = c.lw(data.wrapping_add(PATH_DATA_TRACK_COUNT));
    let count_i = count_lw as i64;
    let max_i = max_full as i64;
    let limit: u64 = if count_i < max_i { count_lw } else { max_full };
    let mut found: u32 = 0;
    let mut out_cur = out;
    let mut dist: Vec<FpuF32> = Vec::new();
    if count_i > 0 {
        let gp = c.g[GP][0] as u32;
        let taken = FpuF32(rd_raw(c, gp.wrapping_sub(GP_TRACK_TAKEN)));
        dist = vec![FpuF32::ZERO; count_i as usize];
        let mut i: u32 = 0;
        let mut off: u32 = 0;
        loop {
            let items = c.lw(data.wrapping_add(PATH_DATA_TRACK_PATHS)) as u32;
            let record = items.wrapping_add(off);
            let d = path_bounds_distance_value(c, record, p);
            dist[i as usize] = d;
            if d.eq_s(FpuF32::ZERO) {
                let items = c.lw(data.wrapping_add(PATH_DATA_TRACK_PATHS)) as u32;
                found = found.wrapping_add(1);
                dist[i as usize] = taken;
                let path = sx(items.wrapping_add(off));
                wr32(c, out_cur, path as u32);
                if sx(found) == limit {
                    break;
                }
                out_cur = out_cur.wrapping_add(4);
            }
            let count_now = c.lw(data.wrapping_add(PATH_DATA_TRACK_COUNT));
            i = i.wrapping_add(1);
            off = sx(off.wrapping_add(TRACK_PATH_STRIDE)) as u32;
            let more = (sx(i) as i64) < (count_now as i64);
            if !more {
                break;
            }
        }
    }
    if (sx(found) as i64) < (limit as i64) {
        let gp = c.g[GP][0] as u32;
        let used = FpuF32(rd_raw(c, gp.wrapping_sub(GP_TRACK_TAKEN_2)));
        loop {
            let count_now = c.lw(data.wrapping_add(PATH_DATA_TRACK_COUNT));
            let count_i = count_now as i64;
            let next_found = found.wrapping_add(1);
            let found_off = sx(found.wrapping_shl(2));
            let mut best = dist[0];
            let mut best_idx: u32 = 0;
            if 1i64 < count_i {
                let mut k: u32 = 1;
                loop {
                    let d = dist[k as usize];
                    if d.lt(best) {
                        best = d;
                        best_idx = k;
                    }
                    k = k.wrapping_add(1);
                    if !((sx(k) as i64) < count_i) {
                        break;
                    }
                }
            }
            let items = c.lw(data.wrapping_add(PATH_DATA_TRACK_PATHS)) as u32;
            let offset = sx(best_idx.wrapping_mul(TRACK_PATH_STRIDE));
            let out_addr = (found_off as u32).wrapping_add(out);
            let path = sx(items.wrapping_add(offset as u32)) as u32;
            found = next_found;
            dist[best_idx as usize] = used;
            wr32(c, out_addr, path);
            let more = (sx(found) as i64) < (limit as i64);
            if !more {
                break;
            }
        }
    }
    Ok(found)
}

// --- Path_Read (0x0026a180). -------------------------------------------------------------------

/// `int Path_Read(cPath* path, const char* data)` (0x26a180): call the path vtable slot 3
/// (delta at `vt+0x18`, method at `vt+0x1c`) with `this + delta`, read the item count and per
/// item a pair of ints and the vtable slot 4 call `(this + delta, cursor, a, b)` advancing the
/// cursor by `b`, then read two counts, three 12-byte vectors, the segment list (calling
/// `Path_ReadSegment` per 16-byte record) and the event list (calling `Path_ReadEvent`), and
/// return the bytes consumed. The internal `PathData_ReadInt` copies are folded into native raw
/// 4-byte stream reads; virtual targets and slot deltas are reloaded where the old body reloads
/// them.
pub fn path_read(c: &mut Cpu, path_full: u64, data_full: u64) -> R<u32> {
    let path = path_full as u32;
    let data = data_full as u32;
    let vt_low = read_path(c, path, |p| p.vtable);
    let slot3_delta = c.lh(vt_low.wrapping_add(PATH_VT_SLOT3)) as u32;
    let slot3_fn = c.lw(vt_low.wrapping_add(PATH_VT_SLOT3 + 4)) as u32;
    let slot3_receiver = sx(path.wrapping_add(slot3_delta));
    // The slot-3 method (`populateDataWithDefaults`) fills the path's own words.
    c.lend_whole(&[path], |c| {
        call_full(c, slot3_fn, [slot3_receiver, data_full, 0, 0, 0, 0, 0, 0])
    })?;

    let n_word = load_raw_u32(c, data);
    let mut cursor = data.wrapping_add(4);
    let n = n_word as i32;
    if n > 0 {
        let mut i: u32 = 0;
        loop {
            let a_word = load_raw_u32(c, cursor);
            cursor = cursor.wrapping_add(4);
            let b_word = load_raw_u32(c, cursor);
            cursor = cursor.wrapping_add(4);
            let item_vt = read_path(c, path, |p| p.vtable);
            let slot4_delta = c.lh(item_vt.wrapping_add(PATH_VT_SLOT4)) as u32;
            let slot4_fn = c.lw(item_vt.wrapping_add(PATH_VT_SLOT4 + 4)) as u32;
            let receiver = sx(path.wrapping_add(slot4_delta));
            i = i.wrapping_add(1);
            // The slot-4 method (`populateDataWithData`) fills the path's own words.
            c.lend_whole(&[path], |c| {
                call_full(
                    c,
                    slot4_fn,
                    [receiver, sx(cursor), sx(a_word), sx(b_word), 0, 0, 0, 0],
                )
            })?;
            cursor = cursor.wrapping_add(b_word);
            if !((sx(i) as i64) < (n as i64)) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0026_a1e0);
            }
        }
    }

    let count1_word = load_raw_u32(c, cursor);
    cursor = cursor.wrapping_add(4);
    with_path(c, path, |p| p.num_nodes = count1_word as i32);
    let count2_word = load_raw_u32(c, cursor);
    cursor = cursor.wrapping_add(4);
    with_path(c, path, |p| p.num_events = count2_word as i32);

    let src_a = cursor;
    cursor = cursor.wrapping_add(0xc);
    // `PathData_ReadVec3` writes the vector at path + 0xc.
    c.lend_whole(&[path], |c| {
        call_full(
            c,
            PATH_DATA_READ_VEC3,
            [sx(path.wrapping_add(0xc)), sx(src_a), 0, 0, 0, 0, 0, 0],
        )
    })?;
    let src_b = cursor;
    cursor = cursor.wrapping_add(0xc);
    // `PathData_ReadVec3` writes the vector at path + 0x1c.
    c.lend_whole(&[path], |c| {
        call_full(
            c,
            PATH_DATA_READ_VEC3,
            [sx(path.wrapping_add(0x1c)), sx(src_b), 0, 0, 0, 0, 0, 0],
        )
    })?;
    let src_c = cursor;
    cursor = cursor.wrapping_add(0xc);
    // `PathData_ReadVec3` writes the vector at path + 0x28.
    c.lend_whole(&[path], |c| {
        call_full(
            c,
            PATH_DATA_READ_VEC3,
            [sx(path.wrapping_add(0x28)), sx(src_c), 0, 0, 0, 0, 0, 0],
        )
    })?;

    let seg_count = sx(read_path(c, path, |p| p.num_nodes) as u32);
    with_path(c, path, |p| p.nodes = cursor);
    if (seg_count as i64) > 0 {
        let mut idx: u32 = 0;
        loop {
            let items = read_path(c, path, |p| p.nodes);
            let dst = sx(items.wrapping_add(idx.wrapping_shl(4)));
            idx = idx.wrapping_add(1);
            c.lend_whole(&[path], |c| {
                call_full(
                    c,
                    PATH_READ_SEGMENT,
                    [path_full, sx(cursor), dst, 0, 0, 0, 0, 0],
                )
            })?;
            let count_now = sx(read_path(c, path, |p| p.num_nodes) as u32);
            let more = (sx(idx) as i64) < (count_now as i64);
            cursor = cursor.wrapping_add(0x10);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0026_a2a8);
            }
        }
    }

    let events = sx(read_path(c, path, |p| p.num_events) as u32);
    with_path(c, path, |p| p.events = cursor);
    if (events as i64) > 0 {
        let mut idx: u32 = 0;
        loop {
            let items = read_path(c, path, |p| p.events);
            let dst = sx(items.wrapping_add(idx.wrapping_shl(4)));
            idx = idx.wrapping_add(1);
            c.lend_whole(&[path], |c| {
                call_full(
                    c,
                    PATH_READ_EVENT,
                    [path_full, sx(cursor), dst, 0, 0, 0, 0, 0],
                )
            })?;
            let count_now = sx(read_path(c, path, |p| p.num_events) as u32);
            let more = (sx(idx) as i64) < (count_now as i64);
            cursor = cursor.wrapping_add(0x10);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0026_a2e8);
            }
        }
    }
    Ok(cursor.wrapping_sub(data))
}

// --- PathData_GetField4C (0x0026ade8). --------------------------------------------------------

/// `int PathData_GetField4C(PathData* self)` (0x26ade8): the file-loaded flag at `+0x4c`.
pub fn path_data_get_field_4c(c: &mut Cpu, this: u32) -> u32 {
    c.lw(this.wrapping_add(PATH_DATA_FILE_LOADED)) as u32
}

// --- PathData_LoadFile (0x0026ada8). ----------------------------------------------------------

/// `void PathData_LoadFile(PathData* self, const char* name)` (0x26ada8): load the compressed
/// file through `EAFile_LoadDecompressedThunk(name, 0)`, remember the buffer at `+0x48`, mark
/// `+0x4c` loaded, then parse it with `PathData_Parse`.
pub fn path_data_load_file(c: &mut Cpu, this_full: u64, name_full: u64) -> R<()> {
    let this = this_full as u32;
    let buffer = call_full(c, EA_LOAD_DECOMP, [name_full, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, this.wrapping_add(PATH_DATA_FILE_BUFFER), buffer as u32);
    wr32(c, this.wrapping_add(PATH_DATA_FILE_LOADED), 1);
    call_full(c, PATH_DATA_PARSE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- PathData_ReloadPaths (0x0026ae70). --------------------------------------------------------

/// `void PathData_ReloadPaths(PathData* self, const char* file)` (0x26ae70): free the old
/// buffer (or call `PathData_LoadFile` when there was none), clear `+0x48`, load the file again
/// through the decompression thunk, store it at `+0x48`, read the dead header int into a lent
/// word, then re-read the AI and track path sections with the advanced cursor.
pub fn path_data_reload_paths(c: &mut Cpu, this_full: u64, file_full: u64) -> R<()> {
    let this = this_full as u32;
    let old = c.lw(this.wrapping_add(PATH_DATA_FILE_BUFFER));
    if old != 0 {
        call_full(c, MEM_MAN_FREE, [old, file_full, 0, 0, 0, 0, 0, 0])?;
        wr32(c, this.wrapping_add(PATH_DATA_FILE_BUFFER), 0);
    } else {
        call_full(
            c,
            PATH_DATA_LOAD_FILE,
            [this_full, file_full, 0, 0, 0, 0, 0, 0],
        )?;
        wr32(c, this.wrapping_add(PATH_DATA_FILE_BUFFER), 0);
    }
    let loaded = call_full(c, EA_LOAD_DECOMP, [file_full, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, this.wrapping_add(PATH_DATA_FILE_BUFFER), loaded as u32);
    let cursor = sx((loaded as u32).wrapping_add(4));
    // The header int nobody reads, lent to `PathData_ReadInt`, which fills it.
    lend(c, 0x10, |c, header| {
        call_full(
            c,
            PATH_DATA_READ_INT,
            [sx(header), loaded, 0, 0, 0, 0, 0, 0],
        )
    })?;
    let ai = call_full(
        c,
        PATH_DATA_READ_AI_PATHS,
        [this_full, cursor, 0, 0, 0, 0, 0, 0],
    )?;
    let next = sx((cursor as u32).wrapping_add(ai as u32));
    call_full(
        c,
        PATH_DATA_READ_TRACK_PATHS,
        [this_full, next, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- NetEventFD_dtor (0x00269da0). -------------------------------------------------------------

/// `void NetEventFD_dtor(NetEventFD* self, int flags)` (0x269da0): tail into the base
/// `NetEvent_dtor` (0x267e18) with the whole incoming `this` and `flags` lanes.
pub fn net_event_fd_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    call_full(c, NET_EVENT_DTOR, [this_full, flags_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- NetEventFE_dtor (0x00269e20). -------------------------------------------------------------

/// `void NetEventFE_dtor(NetEventFE* self, int flags)` (0x269e20): the 0xFE variant, same
/// `NetEvent_dtor` call with the whole incoming lanes.
pub fn net_event_fe_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    call_full(c, NET_EVENT_DTOR, [this_full, flags_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cPrivateMessage_dtor (0x002688e0). --------------------------------------------------------

/// `void cPrivateMessage::~cPrivateMessage(this, flags)` (0x2688e0): store the class vtable at
/// `+0xc`, destroy the three `cBXString`s at `+8`, `+4`, `+0` with flag 2, and call
/// `operator delete` with the whole incoming `this` when bit 0 of the whole incoming `flags` is
/// set.
pub fn c_private_message_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    wr32(
        c,
        this.wrapping_add(PRIVATE_MESSAGE_VTABLE),
        PRIVATE_MESSAGE_VTABLE_VALUE,
    );
    call_full(
        c,
        CBXSTRING_DTOR,
        [
            sx(this.wrapping_add(0x8)),
            PRIVATE_MESSAGE_DTOR_FLAGS,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(
        c,
        CBXSTRING_DTOR,
        [
            sx(this.wrapping_add(0x4)),
            PRIVATE_MESSAGE_DTOR_FLAGS,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(
        c,
        CBXSTRING_DTOR,
        [this_full, PRIVATE_MESSAGE_DTOR_FLAGS, 0, 0, 0, 0, 0, 0],
    )?;
    if (flags_full & 1) != 0 {
        call_full(c, OPERATOR_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- cSetupMan_ClientRecvMsg1 (0x00269008) / ClientRecvMsg3 (0x002690c8). ----------------------

/// Shared body of the two client message builders: store the whole incoming `a2` low word at
/// `this`, call `cSetupMan_SetLocalCharacter` with all four incoming lanes, allocate the 8-byte
/// message (`0x480488`) and fill type/vtable, allocate the 0xc-byte node (`0x4804a8`), link the
/// message at `node+8` when `node+8` is not zero (wrapping), then splice the node before the
/// head from `*(gp-0xc8)+0xf0` and return the head word (the old body's remaining `v0`).
pub fn csetupman_client_recv_msg(
    c: &mut Cpu,
    this_full: u64,
    a1_full: u64,
    a2_full: u64,
    a3_full: u64,
    msg_type: u64,
) -> R<u32> {
    let this = this_full as u32;
    wr32(c, this, a2_full as u32);
    call_full(
        c,
        SET_LOCAL_CHARACTER,
        [this_full, a1_full, a2_full, a3_full, 0, 0, 0, 0],
    )?;
    let gp = c.g[GP][0] as u32;
    let list = c.lw(gp.wrapping_sub(SETUP_MAN_GP_LIST));
    let msg = call_full(
        c,
        MEM_MAN_ALLOC,
        [MESSAGE_SIZE, MESSAGE_TAG, ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    let msg_low = msg as u32;
    wr32(c, msg_low, msg_type as u32);
    wr32(c, msg_low.wrapping_add(4), MESSAGE_VTABLE);
    let head = c.lw((list as u32).wrapping_add(SETUP_MAN_LIST_HEAD));
    let node = call_full(
        c,
        MEM_MAN_ALLOC,
        [NODE_SIZE, NODE_TAG, ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    let node_low = node as u32;
    if sx(node_low.wrapping_add(8)) != 0 {
        wr32(c, node_low.wrapping_add(8), msg_low);
    }
    let head_low = head as u32;
    wr32(c, node_low, head_low);
    let next = c.lw(head_low.wrapping_add(4));
    wr32(c, node_low.wrapping_add(4), next as u32);
    let after = c.lw(head_low.wrapping_add(4));
    wr32(c, after as u32, node_low);
    wr32(c, head_low.wrapping_add(4), node_low);
    Ok(head_low)
}

/// `void cSetupMan_ClientRecvMsg1(self, a1, a2)` (0x269008): queue message kind 0xf3.
pub fn csetupman_client_recv_msg1(
    c: &mut Cpu,
    this_full: u64,
    a1_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<u32> {
    csetupman_client_recv_msg(c, this_full, a1_full, a2_full, a3_full, MESSAGE_TYPE_1)
}

/// `void cSetupMan_ClientRecvMsg3(self, a1, a2)` (0x2690c8): queue message kind 0xf4.
pub fn csetupman_client_recv_msg3(
    c: &mut Cpu,
    this_full: u64,
    a1_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<u32> {
    csetupman_client_recv_msg(c, this_full, a1_full, a2_full, a3_full, MESSAGE_TYPE_3)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_path_query_events(c: &mut Cpu) {
    adapt(c, e_path_query_events)
}

fn e_path_query_events(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_query_events(
        c,
        a.d(0) as u32,
        a.d(1) as u32,
        a.d(2),
        a.f(0),
        a.f(1),
    )))
}

fn a_path_get_point_at_distance(c: &mut Cpu) {
    adapt(c, e_path_get_point_at_distance)
}

fn e_path_get_point_at_distance(c: &mut Cpu, a: &Args) -> Done {
    let out = a.d(0);
    let track = a.d(1) as u32;
    let in_range = a.d(2);
    let t = a.f(0);
    Ok(Out::raw(path_get_point_at_distance(
        c, out, track, in_range, t,
    )))
}

fn a_path_has_event_in_range(c: &mut Cpu) {
    adapt(c, e_path_has_event_in_range)
}

fn e_path_has_event_in_range(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_has_event_in_range(
        c,
        a.d(0) as u32,
        a.f(0),
        a.f(1),
    )))
}

fn a_path_data_parse(c: &mut Cpu) {
    adapt(c, e_path_data_parse)
}

fn e_path_data_parse(c: &mut Cpu, a: &Args) -> Done {
    path_data_parse(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_path_data_free(c: &mut Cpu) {
    adapt(c, e_path_data_free)
}

fn e_path_data_free(c: &mut Cpu, a: &Args) -> Done {
    path_data_free(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_path_data_get_track_path(c: &mut Cpu) {
    adapt(c, e_path_data_get_track_path)
}

fn e_path_data_get_track_path(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_data_get_track_path(
        c,
        a.d(0) as u32,
        a.d(1) as u32,
    )))
}

fn a_path_data_get_ai_path(c: &mut Cpu) {
    adapt(c, e_path_data_get_ai_path)
}

fn e_path_data_get_ai_path(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_data_get_ai_path(
        c,
        a.d(0) as u32,
        a.d(1) as u32,
    )))
}

fn a_path_data_find_near_ai_paths(c: &mut Cpu) {
    adapt(c, e_path_data_find_near_ai_paths)
}

fn e_path_data_find_near_ai_paths(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_data_find_near_ai_paths(
        c,
        a.d(0) as u32,
        a.d(1) as u32,
        a.d(2),
        a.d(3),
        a.d(4),
    )?))
}

fn a_path_data_find_near_track_paths(c: &mut Cpu) {
    adapt(c, e_path_data_find_near_track_paths)
}

fn e_path_data_find_near_track_paths(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_data_find_near_track_paths(
        c,
        a.d(0) as u32,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_path_read(c: &mut Cpu) {
    adapt(c, e_path_read)
}

fn e_path_read(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_read(c, a.d(0), a.d(1))?))
}

fn a_path_data_get_field_4c(c: &mut Cpu) {
    adapt(c, e_path_data_get_field_4c)
}

fn e_path_data_get_field_4c(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_data_get_field_4c(c, a.d(0) as u32)))
}

fn a_path_data_load_file(c: &mut Cpu) {
    adapt(c, e_path_data_load_file)
}

fn e_path_data_load_file(c: &mut Cpu, a: &Args) -> Done {
    path_data_load_file(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_path_data_reload_paths(c: &mut Cpu) {
    adapt(c, e_path_data_reload_paths)
}

fn e_path_data_reload_paths(c: &mut Cpu, a: &Args) -> Done {
    path_data_reload_paths(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_net_event_fd_dtor(c: &mut Cpu) {
    adapt(c, e_net_event_fd_dtor)
}

fn e_net_event_fd_dtor(c: &mut Cpu, a: &Args) -> Done {
    net_event_fd_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_net_event_fe_dtor(c: &mut Cpu) {
    adapt(c, e_net_event_fe_dtor)
}

fn e_net_event_fe_dtor(c: &mut Cpu, a: &Args) -> Done {
    net_event_fe_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_c_private_message_dtor(c: &mut Cpu) {
    adapt(c, e_c_private_message_dtor)
}

fn e_c_private_message_dtor(c: &mut Cpu, a: &Args) -> Done {
    c_private_message_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_csetupman_client_recv_msg1(c: &mut Cpu) {
    adapt(c, e_csetupman_client_recv_msg1)
}

fn e_csetupman_client_recv_msg1(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(csetupman_client_recv_msg1(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_csetupman_client_recv_msg3(c: &mut Cpu) {
    adapt(c, e_csetupman_client_recv_msg3)
}

fn e_csetupman_client_recv_msg3(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(csetupman_client_recv_msg3(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// PathData_Parse called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_data_parse(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026adf0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_data_parse)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let r = path_data_parse(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PathData_GetTrackPath called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_data_get_track_path(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026af70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_data_get_track_path)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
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
        let r = path_data_get_track_path(
            c,
            ssx3_ee_rt::cpu::sx(x0) as u32,
            ssx3_ee_rt::cpu::sx(x1) as u32,
        );
        done_u32(c, ra, Ok(r));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PathData_GetAIPath called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_data_get_ai_path(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026af88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_data_get_ai_path)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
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
        let r = path_data_get_ai_path(
            c,
            ssx3_ee_rt::cpu::sx(x0) as u32,
            ssx3_ee_rt::cpu::sx(x1) as u32,
        );
        done_u32(c, ra, Ok(r));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Path_Read called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_read(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026a180;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_read)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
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
        let r = path_read(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PathData_LoadFile called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_data_load_file(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026ada8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_data_load_file)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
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
        let r = path_data_load_file(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PathData_GetField4C called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_data_get_field_4c(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026ade8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_data_get_field_4c)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let r = path_data_get_field_4c(c, ssx3_ee_rt::cpu::sx(x0) as u32);
        done_u32(c, ra, Ok(r));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PathData_Free called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_data_free(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026af00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_data_free)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let r = path_data_free(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PathData_FindNearTrackPaths called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_data_find_near_track_paths(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026b178;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_data_find_near_track_paths)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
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
        let r = path_data_find_near_track_paths(
            c,
            ssx3_ee_rt::cpu::sx(x0) as u32,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Path_GetPointAtDistance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_get_point_at_distance(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026ab20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_get_point_at_distance)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let out = ssx3_ee_rt::cpu::sx(x0);
        let track = ssx3_ee_rt::cpu::sx(x1) as u32;
        let in_range = ssx3_ee_rt::cpu::sx(x2);
        let t = ssx3_game_base::ps2f::FpuF32(f0);
        let v = path_get_point_at_distance(c, out, track, in_range, t);
        done_u64(c, ra, Ok(v));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0026_aa80, a_path_query_events, "Path_QueryEvents"),
    (
        0x0026_ab20,
        a_path_get_point_at_distance,
        "Path_GetPointAtDistance",
    ),
    (
        0x0026_ac88,
        a_path_has_event_in_range,
        "Path_HasEventInRange",
    ),
    (0x0026_adf0, a_path_data_parse, "PathData_Parse"),
    (0x0026_af00, a_path_data_free, "PathData_Free"),
    (
        0x0026_af70,
        a_path_data_get_track_path,
        "PathData_GetTrackPath",
    ),
    (0x0026_af88, a_path_data_get_ai_path, "PathData_GetAIPath"),
    (
        0x0026_afb8,
        a_path_data_find_near_ai_paths,
        "PathData_FindNearAIPaths",
    ),
    (
        0x0026_b178,
        a_path_data_find_near_track_paths,
        "PathData_FindNearTrackPaths",
    ),
    (0x0026_a180, a_path_read, "Path_Read"),
    (0x0026_ade8, a_path_data_get_field_4c, "PathData_GetField4C"),
    (0x0026_ada8, a_path_data_load_file, "PathData_LoadFile"),
    (
        0x0026_ae70,
        a_path_data_reload_paths,
        "PathData_ReloadPaths",
    ),
    (0x0026_9da0, a_net_event_fd_dtor, "NetEventFD_dtor"),
    (0x0026_9e20, a_net_event_fe_dtor, "NetEventFE_dtor"),
    (
        0x0026_88e0,
        a_c_private_message_dtor,
        "cPrivateMessage_dtor",
    ),
    (
        0x0026_9008,
        a_csetupman_client_recv_msg1,
        "cSetupMan_ClientRecvMsg1",
    ),
    (
        0x0026_90c8,
        a_csetupman_client_recv_msg3,
        "cSetupMan_ClientRecvMsg3",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    const TRACK_COUNT: u32 = 0x08;
    const TRACK_START_X: u32 = 0x0c;
    const TRACK_START_Y: u32 = 0x10;
    const TRACK_START_Z: u32 = 0x14;
    const TRACK_SEGMENTS: u32 = 0x18;
    const AI_PATH_ENABLED: u32 = 0x3c;
    const PATH_REC_VTABLE: u32 = 0x34;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};

    /// This module's gate word and magic (`target/gate/native/n29/gates.tsv` row
    /// `bxstringctor_3`).
    const GATE: u32 = DATA + 0x41d0;
    const MAGIC: u32 = 0x5e29_0009;

    /// This module's private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x0174_0000;
    const RESULT: u32 = FIX;

    // Fixture blocks (each fresh machine, so these may share the range across tests).
    const QUERY_LIST: u32 = FIX + 0x100;
    const QUERY_RANGES: u32 = FIX + 0x200;
    const QUERY_OUT: u32 = FIX + 0x400;

    const PT_TRACK: u32 = FIX + 0x1000;
    const PT_SEGS: u32 = FIX + 0x1100;
    const PT_OUT: u32 = FIX + 0x1300;
    const PT_RANGE: u32 = FIX + 0x1400;

    const HE_LIST: u32 = FIX + 0x3000;
    const HE_ITEMS: u32 = FIX + 0x3100;

    const PARSE_THIS: u32 = FIX + 0x5000;
    const PARSE_BUF: u32 = FIX + 0x5200;

    const FREE_THIS: u32 = FIX + 0x7000;
    const FREE_PTR_A: u32 = FIX + 0x7200;
    const FREE_PTR_T: u32 = FIX + 0x7300;
    const FREE_PTR_F: u32 = FIX + 0x7400;

    const GTRACK_THIS: u32 = FIX + 0x9000;
    const GAI_THIS: u32 = FIX + 0x9200;

    const FT_DATA: u32 = FIX + 0xa000;
    const FT_ITEMS: u32 = FIX + 0xa100;
    const FT_POS: u32 = FIX + 0xa800;
    const FT_OUT: u32 = FIX + 0xa900;

    const FA_DATA: u32 = FIX + 0xc000;
    const FA_ITEMS: u32 = FIX + 0xc100;
    const FA_POINT: u32 = FIX + 0xc800;
    const FA_OUT: u32 = FIX + 0xc900;

    const READ_PATH: u32 = FIX + 0x20100;
    const READ_DATA: u32 = FIX + 0x21000;
    const READ_VT: u32 = FIX + 0x23000;

    const F4C_THIS: u32 = FIX + 0x26000;

    const LOAD_THIS: u32 = FIX + 0x28000;
    const LOAD_NAME: u32 = FIX + 0x28100;

    const RELOAD_THIS: u32 = FIX + 0x2a000;
    const RELOAD_FILE: u32 = FIX + 0x2a100;
    const RELOAD_OLD: u32 = FIX + 0x2a200;

    const NET_THIS: u32 = FIX + 0x2c000;

    const PM_THIS: u32 = FIX + 0x2e000;

    const RECV_THIS: u32 = FIX + 0x30000;
    const RECV_LIST: u32 = FIX + 0x30100;
    const RECV_HEAD: u32 = FIX + 0x30200;
    const RECV_MSG: u32 = FIX + 0x30300;
    const RECV_NODE: u32 = FIX + 0x30400;
    const RECV_CFG: u32 = FIX + 0x30500;
    const RECV_LINK: u32 = FIX + 0x30600;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_raw_u32(c: &mut Cpu, a: u32, v: u32) {
        for i in 0..4u32 {
            c.bus.write8(a.wrapping_add(i), (v >> (8 * i)) as u8);
        }
    }

    // --- Gated callee fakes. ------------------------------------------------------------------

    fn fake_gate(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    macro_rules! gated_log {
        ($name:ident, $shard:ident, $slot:ident, $gen:ident, $addr:expr) => {
            fn $name(c: &mut Cpu) {
                if !fake_gate(c) {
                    return fall_back(c);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $addr, ra);
            }
        };
    }

    macro_rules! gated_log_v0 {
        ($name:ident, $shard:ident, $slot:ident, $gen:ident, $addr:expr, $v0:expr) => {
            fn $name(c: &mut Cpu) {
                if !fake_gate(c) {
                    return fall_back(c);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $addr, ra);
                c.g[V0][0] = $v0;
            }
        };
    }

    gated_log!(
        fake_read_vec3,
        s07,
        OVERRIDE_0026BA48,
        f_0026ba48__generated,
        0x0026_ba48
    );
    gated_log!(
        fake_read_segment,
        s07,
        OVERRIDE_0026A338,
        f_0026a338__generated,
        0x0026_a338
    );
    gated_log!(
        fake_read_event,
        s07,
        OVERRIDE_0026A378,
        f_0026a378__generated,
        0x0026_a378
    );
    gated_log!(
        fake_init_ai_fields,
        s07,
        OVERRIDE_00269EC0,
        f_00269ec0__generated,
        0x0026_9ec0
    );
    gated_log!(
        fake_read_ai_field,
        s07,
        OVERRIDE_00269ED8,
        f_00269ed8__generated,
        0x0026_9ed8
    );
    gated_log!(
        fake_init_track_fields,
        s07,
        OVERRIDE_0026A068,
        f_0026a068__generated,
        0x0026_a068
    );
    gated_log!(
        fake_read_track_field,
        s07,
        OVERRIDE_0026A070,
        f_0026a070__generated,
        0x0026_a070
    );
    gated_log!(
        fake_parse,
        s07,
        OVERRIDE_0026ADF0,
        f_0026adf0__generated,
        0x0026_adf0
    );
    gated_log!(
        fake_load_file,
        s07,
        OVERRIDE_0026ADA8,
        f_0026ada8__generated,
        0x0026_ada8
    );
    gated_log!(
        fake_net_event_dtor,
        s07,
        OVERRIDE_00267E18,
        f_00267e18__generated,
        0x0026_7e18
    );
    gated_log!(
        fake_set_local_character,
        s07,
        OVERRIDE_00264CF0,
        f_00264cf0__generated,
        0x0026_4cf0
    );
    gated_log!(
        fake_operator_delete,
        s10,
        OVERRIDE_00317E50,
        f_00317e50__generated,
        0x0031_7e50
    );
    gated_log!(
        fake_mem_free,
        s10,
        OVERRIDE_00317E98,
        f_00317e98__generated,
        0x0031_7e98
    );
    gated_log!(
        fake_cbxstring_dtor,
        s10,
        OVERRIDE_00318260,
        f_00318260__generated,
        0x0031_8260
    );
    gated_log!(
        fake_load_decomp,
        s14,
        OVERRIDE_003E22F0,
        f_003e22f0__generated,
        0x003e_22f0
    );

    gated_log_v0!(
        fake_read_ai_paths,
        s07,
        OVERRIDE_0026B410,
        f_0026b410__generated,
        0x0026_b410,
        0x10
    );
    gated_log_v0!(
        fake_read_track_paths,
        s07,
        OVERRIDE_0026B310,
        f_0026b310__generated,
        0x0026_b310,
        0x8
    );
    gated_log_v0!(
        fake_read_float_int_pairs,
        s07,
        OVERRIDE_0026B7D8,
        f_0026b7d8__generated,
        0x0026_b7d8,
        0x4
    );
    gated_log_v0!(
        fake_read_markers,
        s07,
        OVERRIDE_0026B880,
        f_0026b880__generated,
        0x0026_b880,
        0x2
    );

    /// `PathData_ReadInt`: copy the raw four bytes unless `dst == src`, then log the call.
    fn fake_read_int(c: &mut Cpu) {
        if !fake_gate(c) {
            return fall_back(c);
        }
        let dst = c.g[A0][0];
        let src = c.g[A1][0];
        if dst != src {
            let (d, s) = (dst as u32, src as u32);
            let mut bytes = [0u8; 4];
            for (i, b) in bytes.iter_mut().enumerate() {
                *b = c.bus.read8(s.wrapping_add(i as u32));
            }
            for (i, b) in bytes.into_iter().enumerate() {
                c.bus.write8(d.wrapping_add(i as u32), b);
            }
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0026_ba68, ra);
    }

    /// `EA_MemAllocNamed`: return the message/node pointer configured in the fixture by size.
    fn fake_mem_alloc(c: &mut Cpu) {
        if !fake_gate(c) {
            return fall_back(c);
        }
        let size = c.g[A0][0];
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0031_7d70, ra);
        let ptr = if size == MESSAGE_SIZE {
            c.bus.read32(RECV_CFG)
        } else if size == NODE_SIZE {
            c.bus.read32(RECV_CFG + 4)
        } else {
            0x0084_0000u32.wrapping_add((size as u32) & 0xfff0)
        };
        c.g[V0][0] = ptr as u64;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0026_ba68, fake_read_int);
            hook(0x0026_ba48, fake_read_vec3);
            hook(0x0026_a338, fake_read_segment);
            hook(0x0026_a378, fake_read_event);
            hook(0x0026_9ec0, fake_init_ai_fields);
            hook(0x0026_9ed8, fake_read_ai_field);
            hook(0x0026_a068, fake_init_track_fields);
            hook(0x0026_a070, fake_read_track_field);
            hook(0x0026_adf0, fake_parse);
            hook(0x0026_ada8, fake_load_file);
            hook(0x0026_7e18, fake_net_event_dtor);
            hook(0x0026_4cf0, fake_set_local_character);
            hook(0x0026_b410, fake_read_ai_paths);
            hook(0x0026_b310, fake_read_track_paths);
            hook(0x0026_b7d8, fake_read_float_int_pairs);
            hook(0x0026_b880, fake_read_markers);
            hook(0x0031_7d70, fake_mem_alloc);
            hook(0x0031_7e50, fake_operator_delete);
            hook(0x0031_7e98, fake_mem_free);
            hook(0x0031_8260, fake_cbxstring_dtor);
            hook(0x003e_22f0, fake_load_decomp);
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- 1. Path_QueryEvents (0x0026aa80). ----------------------------------------------------
    // Branches: hi < lo; count 0/1..4; skipped range (hi < min, max < lo); copied range;
    // overlapping source/destination and list aliasing (re-read count/items); full check against
    // max 0/1/2/3/whole-64 high garbage; item loop end; unaligned out.
    pair!(new_path_query_events, a_path_query_events);

    #[test]
    fn path_query_events_boundary() {
        fakes::boundary_mapped(
            new_path_query_events,
            80,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_aa80, 0);
                c.pc = 0x0026_aa80;
                fill(c, &mut r, QUERY_RANGES, 0x40);
                let count = seed % 5;
                put32(c, QUERY_LIST, count);
                put32(c, QUERY_LIST + 4, QUERY_RANGES);
                let lo = if seed % 11 == 0 {
                    5.0f32
                } else {
                    (seed % 9) as f32 - 4.0
                };
                let hi = if seed % 13 == 0 { lo - 1.0 } else { lo + 3.0 };
                for i in 0..5u32 {
                    let item = QUERY_RANGES + 16 * i;
                    let kind = (seed as u32 + 3 * i) % 5;
                    let (min, max) = match kind {
                        0 => (hi + 1.0, hi + 2.0),
                        1 => (lo - 4.0, lo - 1.0),
                        2 => (lo - 1.0, hi + 1.0),
                        3 => (hi, hi + 1.0),
                        _ => (lo - 1.0, lo),
                    };
                    if seed % 9 == 1 {
                        put32(c, item, 1);
                        put32(c, item + 4, QUERY_RANGES);
                    }
                    put32(c, item + 8, min.to_bits());
                    put32(c, item + 12, max.to_bits());
                }
                let max_full = match seed / 5 % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => 0xdead_beef_0000_0002,
                };
                let out = if seed % 9 == 0 {
                    QUERY_RANGES + (seed % 8)
                } else if seed % 9 == 1 {
                    QUERY_LIST
                } else {
                    QUERY_OUT
                };
                let list = if seed % 6 == 0 {
                    0xdead_beef_0000_0000u64 | QUERY_LIST as u64
                } else {
                    QUERY_LIST as u64
                };
                c.g[A0][0] = list;
                c.g[A1][0] = out as u64;
                c.g[A2][0] = max_full;
                c.f[12] = lo.to_bits();
                c.f[13] = hi.to_bits();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 1b. Path_QueryEvents, the owned core (`path_query_events_value`). ---------------------
    // The same fixture without the aliasing seeds (the core writes nothing, so the list cannot
    // alias an output): the adapter shape "core, then store the records at `out`" must leave the
    // same RAM and result as the old body. Branches: as 1 (hi < lo, counts 0..4, skipped and
    // copied ranges, max 0/1/2/3 and whole-64 garbage).
    fn new_path_query_events_value(c: &mut Cpu) {
        let (list, out) = (arg64(c, 0) as u32, arg64(c, 1) as u32);
        let records = path_query_events_value(c, list, arg64(c, 2), farg(c, 0), farg(c, 1));
        for (n, rec) in records.iter().enumerate() {
            for (j, w) in rec.iter().enumerate() {
                wr32(c, out.wrapping_add(16 * n as u32 + 4 * j as u32), *w);
            }
        }
        set_ret(c, records.len() as u32);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
        c.pc = c.g[RA][0] as u32;
    }

    #[test]
    fn path_query_events_value_boundary() {
        fakes::boundary_mapped(
            new_path_query_events_value,
            80,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_aa81, 0);
                c.pc = 0x0026_aa80;
                fill(c, &mut r, QUERY_RANGES, 0x40);
                put32(c, QUERY_LIST, seed % 5);
                put32(c, QUERY_LIST + 4, QUERY_RANGES);
                let lo = (seed % 9) as f32 - 4.0;
                let hi = if seed % 13 == 0 { lo - 1.0 } else { lo + 3.0 };
                for i in 0..5u32 {
                    let item = QUERY_RANGES + 16 * i;
                    let (min, max) = match (seed + 3 * i) % 5 {
                        0 => (hi + 1.0, hi + 2.0),
                        1 => (lo - 4.0, lo - 1.0),
                        2 => (lo - 1.0, hi + 1.0),
                        3 => (hi, hi + 1.0),
                        _ => (lo - 1.0, lo),
                    };
                    put32(c, item + 8, min.to_bits());
                    put32(c, item + 12, max.to_bits());
                }
                let max_full = match seed / 5 % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => 0xdead_beef_0000_0002,
                };
                c.g[A0][0] = QUERY_LIST as u64;
                c.g[A1][0] = QUERY_OUT as u64;
                c.g[A2][0] = max_full;
                c.f[12] = lo.to_bits();
                c.f[13] = hi.to_bits();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 2. Path_GetPointAtDistance (0x0026ab20). ----------------------------------------------
    // Branches: count 0..4; past end (in_range cleared); t < len first/next segment; multiple
    // advances with len 0/positive/negative; in_range null, normal, whole-64 high-only (writes at
    // address 0) and alias of the segments-pointer field; unaligned out with whole-64 return;
    // PS2 VU multiply/add and FPU subtraction/compare edge values.
    pair!(new_path_get_point_at_distance, a_path_get_point_at_distance);

    /// The `Path_GetPointAtDistance` fixture; `alias`: `in_range` is the track's segment pointer
    /// or address 0 on some seeds.
    fn point_at_distance_setup(c: &mut Cpu, seed: u32, alias: bool) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_ab20, 0);
        c.pc = 0x0026_ab20;
        fill(c, &mut r, PT_TRACK, 0x40);
        fill(c, &mut r, PT_SEGS, 0x40);
        fill(c, &mut r, PT_OUT, 0x20);
        fill(c, &mut r, PT_RANGE, 0x10);
        let count = seed % 5;
        put32(c, PT_TRACK + TRACK_COUNT, count);
        put32(c, PT_TRACK + TRACK_START_X, r.edge_f32());
        put32(c, PT_TRACK + TRACK_START_Y, r.edge_f32());
        put32(c, PT_TRACK + TRACK_START_Z, r.edge_f32());
        let segs = PT_SEGS + if seed % 3 == 0 { seed % 4 } else { 0 };
        put32(c, PT_TRACK + TRACK_SEGMENTS, segs);
        let lens = [2.0f32, 0.0, 5.0, -1.0];
        for i in 0..4u32 {
            let seg = segs.wrapping_add(16 * i);
            put32(c, seg, r.edge_f32());
            put32(c, seg + 4, r.edge_f32());
            put32(c, seg + 8, r.edge_f32());
            let len = lens[((seed as usize) / 5 + i as usize) % 4];
            put32(c, seg + 12, len.to_bits());
        }
        let t = match seed % 4 {
            0 => 1.0f32,
            1 => 100.0,
            2 => 0.0,
            _ => f32::from_bits(r.edge_f32()),
        };
        let track = PT_TRACK;
        let in_range = if seed % 5 == 0 {
            0
        } else if alias && seed % 17 == 0 {
            0xdead_beef_0000_0000u64
        } else if alias && seed % 19 == 0 {
            (PT_TRACK + TRACK_SEGMENTS) as u64
        } else {
            PT_RANGE as u64
        };
        let out = if seed % 7 == 0 {
            0xdead_beef_0000_0000u64 | (PT_OUT + (seed % 5) * 4) as u64
        } else {
            (PT_OUT + (seed % 5) * 4) as u64
        };
        c.g[A0][0] = out;
        c.g[A1][0] = track as u64;
        c.g[A2][0] = in_range;
        c.f[12] = t.to_bits();
    }

    #[test]
    fn path_get_point_at_distance_boundary() {
        fakes::boundary_mapped(
            new_path_get_point_at_distance,
            120,
            &|c, seed| point_at_distance_setup(c, seed, true),
            fakes::kernel_map,
            &[],
        );
    }

    // The owned core: the typed side asks `path_get_point_at_distance_value` and stores the
    // point and the final in-range flag (no aliasing `in_range`: the core writes nothing).
    fn new_point_at_distance_value(c: &mut Cpu) {
        let (out_full, track, in_range) = (arg64(c, 0), arg64(c, 1) as u32, arg64(c, 2));
        let (pos, reached) = path_get_point_at_distance_value(c, track, farg(c, 0));
        if in_range != 0 {
            wr32(c, in_range as u32, reached as u32);
        }
        let q = pos.map(f32::to_bits);
        let bits =
            (q[0] as u128) | (q[1] as u128) << 32 | (q[2] as u128) << 64 | (q[3] as u128) << 96;
        c.bus.write128(out_full as u32, bits);
        c.g[V0][0] = out_full;
        c.bus.write64(RESULT, out_full);
        c.pc = c.g[RA][0] as u32;
    }

    #[test]
    fn path_get_point_at_distance_value_boundary() {
        fakes::boundary_mapped(
            new_point_at_distance_value,
            120,
            &|c, seed| point_at_distance_setup(c, seed, false),
            fakes::kernel_map,
            &[],
        );
    }

    // --- 3. Path_HasEventInRange (0x0026ac88). -------------------------------------------------
    // Branches: count <= 0 (including negative); hi < start; end < lo; overlapping non-event
    // (increments and continues); overlapping 0x12 and 0x14 return 1; no event returns 0;
    // unaligned item base.
    pair!(new_path_has_event_in_range, a_path_has_event_in_range);

    #[test]
    fn path_has_event_in_range_boundary() {
        fakes::boundary_mapped(
            new_path_has_event_in_range,
            120,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_ac88, 0);
                c.pc = 0x0026_ac88;
                fill(c, &mut r, HE_LIST, 0x20);
                fill(c, &mut r, HE_ITEMS, 0x60);
                let count = if seed % 11 == 0 {
                    0xffff_ffffu32
                } else {
                    seed % 5
                };
                put32(c, HE_LIST, count);
                let base = HE_ITEMS + if seed % 6 == 0 { seed % 4 } else { 0 };
                put32(c, HE_LIST + 4, base);
                let lo = ((seed % 9) as f32) - 4.0;
                let hi = if seed % 13 == 0 { lo - 1.0 } else { lo + 3.0 };
                let types = [0u32, 0x12, 0x14, 0x11, 0];
                for i in 0..5u32 {
                    let item = base.wrapping_add(16 * i);
                    put32(c, item, types[((seed as usize) + i as usize) % types.len()]);
                    let (min, max) = match (seed as u32 + i) % 5 {
                        0 => (hi + 1.0, hi + 2.0),
                        1 => (lo - 4.0, lo - 1.0),
                        2 => (lo - 1.0, hi + 1.0),
                        3 => (hi, hi + 1.0),
                        _ => (lo - 1.0, lo),
                    };
                    put32(c, item + 8, min.to_bits());
                    put32(c, item + 12, max.to_bits());
                }
                let list = if seed % 8 == 0 {
                    0xdead_beef_0000_0000u64 | HE_LIST as u64
                } else {
                    HE_LIST as u64
                };
                c.g[A0][0] = list;
                c.f[12] = lo.to_bits();
                c.f[13] = hi.to_bits();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 4. PathData_Parse (0x0026adf0). -------------------------------------------------------
    // Linear body (no conditional branches): all five section calls, header int through the
    // one-call scratch frame, count clearing and cursor accumulation; high bits in this and
    // buffer; returns the last reader's v0.
    pair!(new_path_data_parse, a_path_data_parse);

    #[test]
    fn path_data_parse_boundary() {
        fakes::boundary(new_path_data_parse, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_adf0, 0);
            c.pc = 0x0026_adf0;
            arm(c);
            fill(c, &mut r, PARSE_THIS, 0x80);
            fill(c, &mut r, PARSE_BUF, 0x40);
            put32(
                c,
                PARSE_THIS + PATH_DATA_FILE_BUFFER,
                PARSE_BUF + (seed % 5) * 4,
            );
            let this_full = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64 | PARSE_THIS as u64
            } else {
                PARSE_THIS as u64
            };
            c.g[A0][0] = this_full;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- 5. PathData_Free (0x0026af00). --------------------------------------------------------
    // Branches: AI path null/non-null; track path null/non-null; file buffer null, non-null with
    // flag 0, non-null with flag set; all four stores clearing; high-bit pointer words
    // sign-extended into the free argument.
    pair_void!(new_path_data_free, a_path_data_free);

    #[test]
    fn path_data_free_boundary() {
        fakes::boundary(new_path_data_free, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_af00, 0);
            c.pc = 0x0026_af00;
            arm(c);
            fill(c, &mut r, FREE_THIS, 0x40);
            let hi = if seed & 32 != 0 { 0x8000_0000 } else { 0 };
            put32(
                c,
                FREE_THIS + PATH_DATA_AI_PATHS,
                if seed & 1 != 0 { hi | FREE_PTR_A } else { 0 },
            );
            put32(
                c,
                FREE_THIS + PATH_DATA_TRACK_PATHS,
                if seed & 2 != 0 { hi | FREE_PTR_T } else { 0 },
            );
            put32(
                c,
                FREE_THIS + PATH_DATA_FILE_BUFFER,
                if seed & 4 != 0 { hi | FREE_PTR_F } else { 0 },
            );
            put32(
                c,
                FREE_THIS + PATH_DATA_FILE_LOADED,
                if seed & 8 != 0 { 1 } else { 0 },
            );
            c.g[A0][0] = FREE_THIS as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- 6. PathData_GetTrackPath (0x0026af70). ------------------------------------------------
    // Leaf: base at +0x14 plus index * 0x3c, index low word (zero, small, negative, wrapping)
    // with high bits ignored; sign-extended 32-bit return.
    pair!(new_path_data_get_track_path, a_path_data_get_track_path);

    #[test]
    fn path_data_get_track_path_boundary() {
        fakes::boundary_mapped(
            new_path_data_get_track_path,
            40,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_af70, 0);
                c.pc = 0x0026_af70;
                fill(c, &mut r, GTRACK_THIS, 0x20);
                put32(c, GTRACK_THIS + PATH_DATA_TRACK_PATHS, r.next_u32());
                let idx = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x4000_0000,
                    _ => r.next_u32(),
                };
                c.g[A0][0] = 0xdead_beef_0000_0000u64 | GTRACK_THIS as u64;
                c.g[A1][0] = (r.next_u32() as u64) << 32 | idx as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 7. PathData_GetAIPath (0x0026af88). ---------------------------------------------------
    // Leaf: base at +0xc plus (index << 6), index low word (zero, small, negative, wrapping);
    // high bits ignored; sign-extended 32-bit return.
    pair!(new_path_data_get_ai_path, a_path_data_get_ai_path);

    #[test]
    fn path_data_get_ai_path_boundary() {
        fakes::boundary_mapped(
            new_path_data_get_ai_path,
            40,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_af88, 0);
                c.pc = 0x0026_af88;
                fill(c, &mut r, GAI_THIS, 0x20);
                put32(c, GAI_THIS + PATH_DATA_AI_PATHS, r.next_u32());
                let idx = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x0400_0000,
                    _ => r.next_u32(),
                };
                c.g[A0][0] = 0xdead_beef_0000_0000u64 | GAI_THIS as u64;
                c.g[A1][0] = (r.next_u32() as u64) << 32 | idx as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 8. PathData_FindNearAIPaths (0x0026afb8). ---------------------------------------------
    // Branches: count 0..12 (zero skips both passes); enabledOnly whole-64 zero/nonzero including
    // high-only; pass-1 bounds distance zero vs nonzero and disabled override far; pass-1 early
    // full exit; pass-2 short path with inner minimum search count 1 (skipped) and >1, equal
    // distances, used/far replacement; max negative/sign-extended and whole-64 high garbage;
    // high bits in data/point/out; real Path_BoundsDistance on the old side (its calls not
    // compared).
    pair!(
        new_path_data_find_near_ai_paths,
        a_path_data_find_near_ai_paths
    );

    /// The typed find-near passes ask `path_bounds_distance_value` directly: the old body's
    /// `Path_BoundsDistance` calls (real code) are not compared.
    fn drop_bounds_distance(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == PATH_BOUNDS_DISTANCE {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    #[test]
    fn path_data_find_near_ai_paths_boundary() {
        fakes::boundary_mapped(
            new_path_data_find_near_ai_paths,
            156,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_afb8, 0);
                c.pc = 0x0026_afb8;
                put32(c, GAME_GP.wrapping_sub(GP_AI_FAR), 1.0e30f32.to_bits());
                put32(c, GAME_GP.wrapping_sub(GP_AI_USED), 2.0e30f32.to_bits());
                let count = seed % 13;
                put32(c, FA_DATA + PATH_DATA_AI_COUNT, count);
                put32(c, FA_DATA + PATH_DATA_AI_PATHS, FA_ITEMS);
                fill(c, &mut r, FA_ITEMS, 0x300 / 4);
                fill(c, &mut r, FA_OUT, 0x40 / 4);
                let p = [r.f32(6.0), r.f32(6.0), r.f32(6.0)];
                for k in 0..3u32 {
                    put32(c, FA_POINT + 4 * k, p[k as usize]);
                }
                for i in 0..count {
                    let path = FA_ITEMS + AI_PATH_STRIDE * i;
                    let mode = (seed as u32 + i) % 4;
                    for k in 0..3u32 {
                        let centre = f32::from_bits(p[k as usize]);
                        let (lo, hi) = match mode {
                            0 => (centre - 1.0, centre + 1.0),
                            1 => (centre + 1.0 + (i % 3) as f32, centre + 5.0),
                            _ => (
                                centre + 0.5 + (r.next_u32() % 7) as f32 * 0.25,
                                centre + 9.0,
                            ),
                        };
                        put32(c, path + 0x1c + 4 * k, lo.to_bits());
                        put32(c, path + 0x28 + 4 * k, hi.to_bits());
                    }
                    put32(c, path + AI_PATH_ENABLED, (r.next_u32() % 3 != 0) as u32);
                }
                let max_i = ((seed / 13 % 10) as i32) - 1;
                let max_full = if seed % 17 == 0 {
                    (r.next_u32() as u64) << 32 | max_i as u32 as u64
                } else {
                    max_i as i64 as u64
                };
                let enabled_full = if seed % 2 == 0 {
                    0
                } else if seed % 13 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    1
                };
                c.g[A0][0] = if seed % 11 == 0 {
                    0xdead_beef_0000_0000u64 | FA_DATA as u64
                } else {
                    FA_DATA as u64
                };
                c.g[A1][0] = if seed % 19 == 0 {
                    0xdead_beef_0000_0000u64 | FA_POINT as u64
                } else {
                    FA_POINT as u64
                };
                c.g[A2][0] = if seed % 7 == 0 {
                    0xdead_beef_0000_0000u64 | FA_OUT as u64
                } else {
                    FA_OUT as u64
                };
                c.g[A3][0] = max_full;
                c.g[T0][0] = enabled_full;
            },
            drop_bounds_distance,
            &[],
        );
    }

    // --- 9. PathData_FindNearTrackPaths (0x0026b178). ------------------------------------------
    // Branches: count 0..9; pass-1 zero distance taken and non-zero distances; early full exit;
    // pass-2 selection with count 1 (inner skipped) and >1, equal distances, taken replacement;
    // max 0..11, negative and whole-64 high garbage; whole-64 pos forwarded; high bits in
    // data/out; real Path_BoundsDistance on the old side (its calls not compared).
    pair!(
        new_path_data_find_near_track_paths,
        a_path_data_find_near_track_paths
    );

    #[test]
    fn path_data_find_near_track_paths_boundary() {
        fakes::boundary_mapped(
            new_path_data_find_near_track_paths,
            120,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_b178, 0);
                c.pc = 0x0026_b178;
                let taken = 1.0e37f32.to_bits();
                put32(c, GAME_GP.wrapping_sub(GP_TRACK_TAKEN), taken);
                put32(c, GAME_GP.wrapping_sub(GP_TRACK_TAKEN_2), taken);
                let count = seed % 10;
                put32(c, FT_DATA + PATH_DATA_TRACK_COUNT, count);
                put32(c, FT_DATA + PATH_DATA_TRACK_PATHS, FT_ITEMS);
                fill(c, &mut r, FT_ITEMS, 0x300 / 4);
                fill(c, &mut r, FT_OUT, 0x40 / 4);
                let p = [r.f32(8.0), r.f32(8.0), r.f32(8.0)];
                for k in 0..3u32 {
                    put32(c, FT_POS + 4 * k, p[k as usize]);
                }
                for i in 0..count {
                    let box_at = FT_ITEMS + TRACK_PATH_STRIDE * i;
                    let inside = ((seed as u32 + i) % 3) == 0;
                    for k in 0..3u32 {
                        let centre = f32::from_bits(p[k as usize]);
                        let (lo, hi) = if inside {
                            (centre - 1.0 - (i % 2) as f32, centre + 1.0)
                        } else {
                            let d = 0.5 + ((seed as u32 + i) % 4) as f32;
                            (centre + d, centre + d + 1.0)
                        };
                        put32(c, box_at + 0x1c + 4 * k, lo.to_bits());
                        put32(c, box_at + 0x28 + 4 * k, hi.to_bits());
                    }
                }
                let max = ((seed / 10) % 12) as u32;
                let max_full = if seed % 17 == 0 {
                    (0xdead_beefu64 << 32) | max as u64
                } else if seed % 19 == 0 {
                    (-1i64) as u64
                } else {
                    max as u64
                };
                c.g[A0][0] = if seed % 13 == 0 {
                    0xdead_beef_0000_0000u64 | FT_DATA as u64
                } else {
                    FT_DATA as u64
                };
                c.g[A1][0] = if seed % 11 == 0 {
                    0xdead_beef_0000_0000u64 | FT_POS as u64
                } else {
                    FT_POS as u64
                };
                c.g[A2][0] = if seed % 7 == 0 {
                    0xdead_beef_0000_0000u64 | FT_OUT as u64
                } else {
                    FT_OUT as u64
                };
                c.g[A3][0] = max_full;
            },
            drop_bounds_distance,
            &[],
        );
    }

    // --- 10. Path_Read (0x0026a180). -----------------------------------------------------------
    // Branches: n 0 vs 1..3 item blocks; b sizes 0/1/3/5/8/12 (unaligned cursor); count1 and
    // count2 zero/non-zero loops; both AI and Track vtable slot 3/4 targets and deltas; high bits
    // in path and data lanes; folded PathData_ReadInt calls dropped from the old log. Not reached:
    // vtable/stream aliasing mutations during the loops.
    pair!(new_path_read, a_path_read);

    fn drop_read_int(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == PATH_DATA_READ_INT {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    #[test]
    fn path_read_boundary() {
        fakes::boundary_mapped(
            new_path_read,
            72,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_a180, 0);
                c.pc = 0x0026_a180;
                arm(c);
                fill(c, &mut r, READ_PATH, 0x60);
                fill(c, &mut r, READ_VT, 0x20);
                fill(c, &mut r, READ_DATA, 0x400);
                let n = seed % 4;
                let mut at = READ_DATA;
                put_raw_u32(c, at, n);
                at = at.wrapping_add(4);
                let b_table = [0u32, 1, 3, 5, 8, 12];
                for _ in 0..n {
                    let a = r.next_u32() & 0xffff;
                    let b = b_table[(r.next_u32() as usize) % b_table.len()];
                    put_raw_u32(c, at, a);
                    at = at.wrapping_add(4);
                    put_raw_u32(c, at, b);
                    at = at.wrapping_add(4);
                    at = at.wrapping_add(b);
                }
                let c1 = (seed / 4) % 4;
                let c2 = (seed / 16) % 4;
                put_raw_u32(c, at, c1);
                at = at.wrapping_add(4);
                put_raw_u32(c, at, c2);
                let (fn3, fn4) = if seed % 2 == 1 {
                    (0x0026_a068u32, 0x0026_a070u32)
                } else {
                    (0x0026_9ec0u32, 0x0026_9ed8u32)
                };
                let deltas = [0i16, 4, -4, 8, -8, 0x7ffc, -0x8000];
                let d3 = deltas[(seed as usize / 3) % deltas.len()];
                let d4 = deltas[(seed as usize / 5) % deltas.len()];
                c.bus.write16(READ_VT + PATH_VT_SLOT3, d3 as u16);
                c.bus.write32(READ_VT + PATH_VT_SLOT3 + 4, fn3);
                c.bus.write16(READ_VT + PATH_VT_SLOT4, d4 as u16);
                c.bus.write32(READ_VT + PATH_VT_SLOT4 + 4, fn4);
                put32(c, READ_PATH + PATH_REC_VTABLE, READ_VT);
                let path_full = if seed % 5 == 0 {
                    0xdead_beef_0000_0000u64 | READ_PATH as u64
                } else {
                    READ_PATH as u64
                };
                let data_full = if seed % 7 == 0 {
                    0x8000_0000_0000_0000u64 | READ_DATA as u64
                } else {
                    READ_DATA as u64
                };
                c.g[A0][0] = path_full;
                c.g[A1][0] = data_full;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            drop_read_int,
            &[],
        );
    }

    // --- 11. PathData_GetField4C (0x0026ade8). -------------------------------------------------
    // Leaf: the word at +0x4c, sign-extended (including high-bit values); high bits of this
    // ignored.
    pair!(new_path_data_get_field_4c, a_path_data_get_field_4c);

    #[test]
    fn path_data_get_field_4c_boundary() {
        fakes::boundary_mapped(
            new_path_data_get_field_4c,
            40,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_ade8, 0);
                c.pc = 0x0026_ade8;
                fill(c, &mut r, F4C_THIS, 0x20);
                let v = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put32(c, F4C_THIS + PATH_DATA_FILE_LOADED, v);
                c.g[A0][0] = 0xdead_beef_0000_0000u64 | F4C_THIS as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 12. PathData_LoadFile (0x0026ada8). ---------------------------------------------------
    // Linear: decompression thunk `(name, 0)`, stores buffer at +0x48 and 1 at +0x4c, then
    // `PathData_Parse(this)`; whole-64 this/name lanes; leaves the parse return in v0.
    pair!(new_path_data_load_file, a_path_data_load_file);

    #[test]
    fn path_data_load_file_boundary() {
        fakes::boundary(new_path_data_load_file, 48, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_ada8, 0);
            c.pc = 0x0026_ada8;
            arm(c);
            fill(c, &mut r, LOAD_THIS, 0x40);
            fill(c, &mut r, LOAD_NAME, 0x40);
            c.g[A0][0] = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64 | LOAD_THIS as u64
            } else {
                LOAD_THIS as u64
            };
            c.g[A1][0] = if seed % 4 == 0 {
                0xdead_beef_0000_0000u64 | LOAD_NAME as u64
            } else {
                LOAD_NAME as u64
            };
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- 13. PathData_ReloadPaths (0x0026ae70). ------------------------------------------------
    // Branches: old buffer non-null (free branch, file arg forwarded in a1) vs null (LoadFile
    // branch); thunk store, header int scratch frame, AI/track path section calls; whole-64
    // this/file and high-bit old pointer; leaves the last section return in v0.
    pair!(new_path_data_reload_paths, a_path_data_reload_paths);

    #[test]
    fn path_data_reload_paths_boundary() {
        fakes::boundary(new_path_data_reload_paths, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_ae70, 0);
            c.pc = 0x0026_ae70;
            arm(c);
            fill(c, &mut r, RELOAD_THIS, 0x40);
            fill(c, &mut r, RELOAD_FILE, 0x40);
            put32(
                c,
                RELOAD_THIS + PATH_DATA_FILE_BUFFER,
                if seed % 2 == 0 { 0 } else { RELOAD_OLD },
            );
            c.g[A0][0] = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64 | RELOAD_THIS as u64
            } else {
                RELOAD_THIS as u64
            };
            c.g[A1][0] = if seed % 4 == 0 {
                0x8000_0000_0000_0000u64 | RELOAD_FILE as u64
            } else {
                RELOAD_FILE as u64
            };
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- 14. NetEventFD_dtor (0x00269da0). -----------------------------------------------------
    // One NetEvent_dtor call forwarding whole-64 this and flags; flags low bit set/clear and
    // high-bit variants; V0 left from the callee.
    pair!(new_net_event_fd_dtor, a_net_event_fd_dtor);

    #[test]
    fn net_event_fd_dtor_boundary() {
        fakes::boundary(new_net_event_fd_dtor, 40, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_9da0, 0);
            c.pc = 0x0026_9da0;
            arm(c);
            fill(c, &mut r, NET_THIS, 0x40);
            c.g[A0][0] = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64 | NET_THIS as u64
            } else {
                NET_THIS as u64
            };
            c.g[A1][0] = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0001,
                _ => (r.next_u32() as u64) << 32 | (seed & 1) as u64,
            };
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- 15. NetEventFE_dtor (0x00269e20). -----------------------------------------------------
    // The 0xFE variant: same single NetEvent_dtor call forwarding whole-64 this and flags.
    pair!(new_net_event_fe_dtor, a_net_event_fe_dtor);

    #[test]
    fn net_event_fe_dtor_boundary() {
        fakes::boundary(new_net_event_fe_dtor, 40, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_9e20, 0);
            c.pc = 0x0026_9e20;
            arm(c);
            fill(c, &mut r, NET_THIS, 0x40);
            c.g[A0][0] = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64 | NET_THIS as u64
            } else {
                NET_THIS as u64
            };
            c.g[A1][0] = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0001,
                _ => (r.next_u32() as u64) << 32 | (seed & 1) as u64,
            };
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- 16. cPrivateMessage_dtor (0x002688e0). ------------------------------------------------
    // Branches: flags bit 0 clear (three string dtor calls only) vs set (plus operator delete);
    // vtable store at +0xc; first two calls use low this+8/+4, third/delete forward whole-64
    // this with flag 2; high-bit flags and this.
    pair!(new_c_private_message_dtor, a_c_private_message_dtor);

    #[test]
    fn c_private_message_dtor_boundary() {
        fakes::boundary(new_c_private_message_dtor, 48, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_88e0, 0);
            c.pc = 0x0026_88e0;
            arm(c);
            fill(c, &mut r, PM_THIS, 0x40);
            c.g[A0][0] = if seed % 3 == 0 {
                0xdead_beef_0000_0000u64 | PM_THIS as u64
            } else {
                PM_THIS as u64
            };
            c.g[A1][0] = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff_ffff_fffeu64,
                _ => (r.next_u32() as u64) << 32 | 1,
            };
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- 17. cSetupMan_ClientRecvMsg1 (0x00269008). --------------------------------------------
    // Branches: head pointer zero/head/node/message aliases; message/node pointer aliases
    // (distinct, node==message, swapped, node==head); node+8 wrap skip (node 0xfffffff8); whole-64
    // this/a1/a2/a3 lanes forwarded to SetLocalCharacter; message 0xf3 and the splice stores.
    pair!(new_csetupman_client_recv_msg1, a_csetupman_client_recv_msg1);

    fn recv_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        arm(c);
        fill(c, &mut r, RECV_THIS, 0x40);
        fill(c, &mut r, RECV_LIST, 0x40);
        fill(c, &mut r, RECV_HEAD, 0x40);
        fill(c, &mut r, RECV_MSG, 0x40);
        fill(c, &mut r, RECV_NODE, 0x40);
        fill(c, &mut r, RECV_CFG, 0x20);
        fill(c, &mut r, RECV_LINK, 0x20);
        for head in [RECV_HEAD, RECV_MSG, RECV_NODE] {
            put32(c, head + 4, RECV_LINK);
        }
        put32(c, GAME_GP.wrapping_sub(SETUP_MAN_GP_LIST), RECV_LIST);
        let head = match seed % 5 {
            0 => 0,
            1 => RECV_HEAD,
            2 => RECV_NODE,
            3 => RECV_MSG,
            _ => RECV_HEAD,
        };
        put32(c, RECV_LIST + SETUP_MAN_LIST_HEAD, head);
        let (msg, node) = match seed % 4 {
            0 => (RECV_MSG, RECV_NODE),
            1 => (RECV_MSG, RECV_MSG),
            2 => (RECV_NODE, RECV_MSG),
            _ => (RECV_MSG, RECV_HEAD),
        };
        let node = if seed % 16 == 0 { 0xffff_fff8 } else { node };
        put32(c, RECV_CFG, msg);
        put32(c, RECV_CFG + 4, node);
        c.pc = entry;
        c.g[A0][0] = if seed % 5 == 0 {
            0xdead_beef_0000_0000u64 | RECV_THIS as u64
        } else {
            RECV_THIS as u64
        };
        c.g[A1][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
        c.g[A2][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
        c.g[A3][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
    }

    #[test]
    fn csetupman_client_recv_msg1_boundary() {
        fakes::boundary(new_csetupman_client_recv_msg1, 48, &|c, seed| {
            recv_setup(c, seed, 0x0026_9008)
        });
    }

    // --- 18. cSetupMan_ClientRecvMsg3 (0x002690c8). --------------------------------------------
    // Same shared body and branches as ClientRecvMsg1 with message type 0xf4.
    pair!(new_csetupman_client_recv_msg3, a_csetupman_client_recv_msg3);

    #[test]
    fn csetupman_client_recv_msg3_boundary() {
        fakes::boundary(new_csetupman_client_recv_msg3, 48, &|c, seed| {
            recv_setup(c, seed, 0x0026_90c8)
        });
    }
}
