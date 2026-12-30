//! `bxstringctor_2` (BX library), native (`docs/plans/single-loop.md`, cluster n29, list
//! `list-n29-bx-bxstringctor-2`): the message-11/12/13 setup-man posters, the two net-event
//! clone nodes, the path field readers, the marker-boundary clamp, the reversed event queries,
//! the path direction/closest-point/bounds helpers and the segment reader.
//!
//! Guest layouts stay at their original addresses and offsets: the setup manager at
//! `gp - 0xc8` with its list head at `+0xf0`, the message/list nodes allocated by
//! `cMemMan_alloc`, the path records (`+8` count, `+0xc/+0x10/+0x14` start, `+0x18` segments,
//! `+0x38` base time), the marker list (`+0` count, `+4` entries of 0x10 bytes) and the
//! `.lit4` constants (`gp - 0x4a58`, `gp - 0x4a54`, `gp - 0x4a50`). Calls into code that is
//! still register-level stay `call_full` calls by address with whole 64-bit argument lanes
//! (same-unit callees included) so the call logs match the generated twins'.
//!
//! Floats: path arithmetic runs on [`FpuF32`] in the old FPU operation order; the closest-point
//! vector math runs on [`VuF32`] lane by lane in the old VU0 macro order (the vector subtract,
//! scale, add and the four-lane dot product). Not reproduced on purpose: cycle charges, guest
//! stack frames and saved registers, incidental FPU/VU0 register leftovers, and stale argument
//! registers for callees that ignore them. Kernel services: none.
//!
//! `Path_ReadEvent` (0x0026a378) (n47) reads its 4-byte event key straight from the source (the
//! old body had `PathData_ReadInt` copy it into a stack word and read that back); the key is a
//! Rust value from there to the 21-entry table lookup.
//!
//! The rider's fields these helpers take by pointer (its `position`, `path_pos`, `path_dist_xy`,
//! path params) have value entries for typed callers: `path_get_closest_point_value`,
//! `path_get_closest_point_from_value` (both returning a [`ClosestPoint`]),
//! `path_bounds_distance_value` and `path_find_marker_boundary_value`. The register adapters keep
//! their pointer windows for register-level and by-address callers. The closest-point searches
//! and the marker scan have no event back-edges.

use crate::bxstringctor_3::load_raw_u32;
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_game_base::abi::arg;
#[cfg(test)]
use ssx3_game_base::abi::arg64;
#[cfg(test)]
use ssx3_game_base::abi::farg;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{read_path, read_path_info, read_track_path, with_path_info};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEM_MAN_ALLOC: u32 = 0x0031_7d70;
const PATH_DATA_READ_VEC3: u32 = 0x0026_ba48;
const PATH_DATA_READ_INT: u32 = 0x0026_ba68;
const PATH_DATA_READ_FLOAT: u32 = 0x0026_ba88;
const PATH_QUERY_EVENTS: u32 = 0x0026_aa80;
const PATH_GET_POINT_AT_DISTANCE: u32 = 0x0026_ab20;
const PATH_GET_LENGTH: u32 = 0x0026_ac48;
const PATH_HAS_EVENT_IN_RANGE: u32 = 0x0026_ac88;
/// Loop back-edge head of `Path_ReadEvent`'s key table scan.
const PATH_READ_EVENT_LOOP_HEAD: u32 = 0x0026_a3c4;
/// `D_004453D0`: the 21 event keys, in event-type order.
const PATH_EVENT_KEYS: u32 = 0x0044_53d0;
const PATH_EVENT_KEY_COUNT: u32 = 21;

// --- Guest data and field offsets. -------------------------------------------------------------

/// `gp - 0xc8` holds the setup manager pointer; its list head is at `+0xf0`.
const GP_SETUP_MANAGER_NEG: u32 = 0xc8;
const MGR_LIST_HEAD: u32 = 0xf0;

/// Setup-man message/list allocation names and shared flags.
const ALLOC_FLAGS: u64 = 0x2000_0000;
const ALLOC_MSG_NAME: u64 = 0x0048_0f18;
const ALLOC_LIST_NAME: u64 = 0x0048_04a8;
const ALLOC_NODE_NAME: u64 = 0x0048_0488;
const ALLOC_MSG_SIZE: u32 = 0xc;
const ALLOC_LIST_SIZE: u32 = 0xc;

/// Message kinds and vtables.
const MSG_KIND_FD: u64 = 0xfd;
const MSG_KIND_FE: u64 = 0xfe;
const VT_FD: u64 = 0x0048_13e0;
const VT_FE: u64 = 0x0048_13c0;

/// Event entries of a path (`tPathEventNode`, 0x10 bytes each, in the path file's data).
const RANGE_TYPE: u32 = 0x00;
const RANGE_LO: u32 = 0x08;
const RANGE_HI: u32 = 0x0c;
const RANGE_STRIDE: u32 = 0x10;
const PE_JUMP: u32 = 0x10;
const PE_RESET_ZONE_START: u32 = 0x0c;
const PE_RESET_ZONE_END: u32 = 0x0e;

/// Path cursor (`PathIntersectInfo`) in the fixtures: `Pos` quad at +0, `Param` at +0x10, `NodeID`
/// at +0x14.
#[cfg(test)]
const CURSOR_PARAM: u32 = 0x10;
#[cfg(test)]
const CURSOR_NODE: u32 = 0x14;

/// `.lit4` constants relative to `gp`.
const GP_PATH_FAR: u32 = 0x4a58;
const GP_PATH_FAR_FROM: u32 = 0x4a54;
const GP_PATH_WINDOW: u32 = 0x4a50;

/// Loop back-edge heads.
const DIR_LOOP_HEAD: u32 = 0x0026_a8c0;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.lw(a) as u32)
}

#[inline]
fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    c.sw(a, v.0 as u64);
}

fn rdq(c: &mut Cpu, a: u32) -> [VuF32; 4] {
    let v = c.bus.read128(a);
    [
        VuF32(v as u32),
        VuF32((v >> 32) as u32),
        VuF32((v >> 64) as u32),
        VuF32((v >> 96) as u32),
    ]
}

fn wrq(c: &mut Cpu, a: u32, q: [VuF32; 4]) {
    let bits =
        (q[0].0 as u128) | (q[1].0 as u128) << 32 | (q[2].0 as u128) << 64 | (q[3].0 as u128) << 96;
    c.bus.write128(a, bits);
}

/// A path's node count (as the old `lw`: sign-extended) and its nodes pointer.
fn path_nodes(c: &mut Cpu, path: u32) -> (u64, u32) {
    read_path(c, path, |p| (sx(p.num_nodes as u32), p.nodes))
}

/// A track path's `BaseDistanceLeft`.
fn base_time(c: &mut Cpu, path: u32) -> FpuF32 {
    FpuF32::from_f32(read_track_path(c, path, |p| p.base_distance_left))
}

/// A path's start point as a `Vec4` position (`w = 1`).
fn path_start(c: &mut Cpu, path: u32) -> [VuF32; 4] {
    let s = read_path(c, path, |p| p.start);
    [
        VuF32::from_f32(s[0]),
        VuF32::from_f32(s[1]),
        VuF32::from_f32(s[2]),
        VuF32::ONE,
    ]
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

fn vsub(a: [VuF32; 4], b: [VuF32; 4]) -> [VuF32; 4] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

fn vadd(a: [VuF32; 4], b: [VuF32; 4]) -> [VuF32; 4] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

/// `vmul` by a broadcast scalar.
fn vscale(a: [VuF32; 4], s: VuF32) -> [VuF32; 4] {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The old four-lane VU0 dot product: `vmul` product lanes, then `vaddy.x` into ACC,
/// `vmaddz.x` with the `1.0` in vf6.x, and `vmaddw.x` into vf4.x.
fn vdot4(a: [VuF32; 4], b: [VuF32; 4]) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

// --- cSetupMan_ClientRecvMsg11/12/13 (0x269b90 / 0x269c40 / 0x269cf0). -----------------------

fn new_node(c: &mut Cpu, size: u32, name: u64) -> R<u32> {
    let p = call_full(
        c,
        MEM_MAN_ALLOC,
        [size as u64, name, ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    Ok(p as u32)
}

/// Splice `list` after `head`, writing the message pointer at `list + 8`; returns the old
/// body's final sign-extended `head` in `v0`.
fn splice_after_head(c: &mut Cpu, head: u32, msg: u32, list: u32) -> R<u64> {
    if list.wrapping_add(8) != 0 {
        wr32(c, list.wrapping_add(8), msg);
    }
    wr32(c, list, head);
    let next = rd32(c, head.wrapping_add(4));
    wr32(c, list.wrapping_add(4), next);
    let next_again = rd32(c, head.wrapping_add(4));
    wr32(c, next_again, list);
    wr32(c, head.wrapping_add(4), list);
    Ok(sx(head))
}

/// Shared body of the three `cSetupMan_ClientRecvMsg1x` posters: write the payload into `*self`,
/// allocate a `0xc`-byte `0xFD`/`0xFE` message, read the manager head, allocate the list node and
/// splice it in. Returns `sx(head)`.
fn client_recv_msg_node(
    c: &mut Cpu,
    self_ptr: u32,
    payload: u32,
    kind: u64,
    vt: u64,
    extra: u32,
) -> R<u64> {
    wr32(c, self_ptr, payload);
    let msg = new_node(c, ALLOC_MSG_SIZE, ALLOC_MSG_NAME)?;
    wr32(c, msg, kind as u32);
    wr32(c, msg.wrapping_add(4), vt as u32);
    wr32(c, msg.wrapping_add(8), extra);
    let gp = c.g[GP][0] as u32;
    let mgr = c.lw(gp.wrapping_sub(GP_SETUP_MANAGER_NEG)) as u32;
    let head = c.lw(mgr.wrapping_add(MGR_LIST_HEAD)) as u32;
    let list = new_node(c, ALLOC_LIST_SIZE, ALLOC_LIST_NAME)?;
    splice_after_head(c, head, msg, list)
}

/// `void cSetupMan_ClientRecvMsg11(void* self, int payload)` (0x269b90): queue `0xFD` with
/// `+8 = 0`.
pub fn csetup_man_client_recv_msg11(c: &mut Cpu, self_ptr: u32, payload: u32) -> R<u64> {
    client_recv_msg_node(c, self_ptr, payload, MSG_KIND_FD, VT_FD, 0)
}

/// `void cSetupMan_ClientRecvMsg12(void* self, int payload)` (0x269c40): queue `0xFE` with
/// `+8 = 1`.
pub fn csetup_man_client_recv_msg12(c: &mut Cpu, self_ptr: u32, payload: u32) -> R<u64> {
    client_recv_msg_node(c, self_ptr, payload, MSG_KIND_FE, VT_FE, 1)
}

/// `void cSetupMan_ClientRecvMsg13(void* self, int payload)` (0x269cf0): queue `0xFE` with
/// `+8 = 0`.
pub fn csetup_man_client_recv_msg13(c: &mut Cpu, self_ptr: u32, payload: u32) -> R<u64> {
    client_recv_msg_node(c, self_ptr, payload, MSG_KIND_FE, VT_FE, 0)
}

// --- NetEventFD_Clone / NetEventFE_Clone (0x269dc0 / 0x269e40). --------------------------------

/// Shared clone body: allocate a `0xc`-byte node, read `self->value` at `+8` after the
/// allocation, store kind/vtable/value and return the whole allocation pointer.
fn net_event_clone(c: &mut Cpu, self_full: u64, kind: u64, vt: u64) -> R<u64> {
    let node = call_full(
        c,
        MEM_MAN_ALLOC,
        [
            ALLOC_MSG_SIZE as u64,
            ALLOC_NODE_NAME,
            ALLOC_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let node_lo = node as u32;
    let value = c.lw((self_full as u32).wrapping_add(8));
    wr32(c, node_lo, kind as u32);
    wr32(c, node_lo.wrapping_add(4), vt as u32);
    c.sw(node_lo.wrapping_add(8), value);
    Ok(node)
}

/// `sNode* NetEventFD_Clone(sNode* self)` (0x269dc0): a `0xFD` node carrying `self->value`.
pub fn net_event_fd_clone(c: &mut Cpu, self_full: u64) -> R<u64> {
    net_event_clone(c, self_full, MSG_KIND_FD, VT_FD)
}

/// `sNode* NetEventFE_Clone(sNode* self)` (0x269e40): a `0xFE` node carrying `self->value`.
pub fn net_event_fe_clone(c: &mut Cpu, self_full: u64) -> R<u64> {
    net_event_clone(c, self_full, MSG_KIND_FE, VT_FE)
}

// --- Path_ReadAIField (0x269ed8). -------------------------------------------------------------

/// `void Path_ReadAIField(void* self, const void* src, int id)` (0x269ed8): read the int at
/// `self + 0x38` for id 0x64 and at `self + 0x3c` for id 0x65; any other id does nothing and
/// leaves `0x65` in `v0`. The call forwards the whole `src` lane and the incoming id.
pub fn path_read_a_i_field(c: &mut Cpu, dst: u32, src_full: u64, id_full: u64) -> R<u64> {
    if id_full == 0x64 {
        let dst_addr = sx(dst.wrapping_add(0x38));
        // The callee writes the path's attributes.
        c.lend_at(&[dst_addr as u32], |c| {
            call_full(
                c,
                PATH_DATA_READ_INT,
                [dst_addr, src_full, id_full, 0, 0, 0, 0, 0],
            )
        })
    } else if id_full == 0x65 {
        let dst_addr = sx(dst.wrapping_add(0x3c));
        // The callee writes the path's reset flag.
        c.lend_at(&[dst_addr as u32], |c| {
            call_full(
                c,
                PATH_DATA_READ_INT,
                [dst_addr, src_full, id_full, 0, 0, 0, 0, 0],
            )
        })
    } else {
        Ok(0x65)
    }
}

// --- Path_ReadEvent (0x26a378). ----------------------------------------------------------------

/// `void Path_ReadEvent(void* unused, const char* src, int* dst)` (0x26a378): read one path event
/// from `src` into `dst`: `dst[0]` is the index of the word at `src+0` in the key table (0 when it
/// is not there), `dst[1]` the int at `src+4`, `dst[2]` and `dst[3]` the floats at `src+8` and
/// `src+0xc`. The key is read in place, byte by byte as `src` may be unaligned
/// (`PathData_ReadInt` into a private word was a plain copy of it); the three field copies stay `PathData_ReadInt`/`PathData_ReadFloat` calls into `dst`.
/// Leaves the last callee's `v0`.
pub fn path_read_event(c: &mut Cpu, src_full: u64, dst_full: u64) -> R<()> {
    let key = sx(load_raw_u32(c, src_full as u32));
    let dst = dst_full as u32;
    wr32(c, dst, 0);
    if c.lw(PATH_EVENT_KEYS) != key {
        let mut i = 1u32;
        while i < PATH_EVENT_KEY_COUNT {
            if c.lw(PATH_EVENT_KEYS.wrapping_add(i << 2)) == key {
                wr32(c, dst, i);
                break;
            }
            i += 1;
            if event_due(c) {
                deliver_event_here(c, PATH_READ_EVENT_LOOP_HEAD);
            }
        }
    }
    let src4 = sx((src_full as u32).wrapping_add(4));
    call_full(
        c,
        PATH_DATA_READ_INT,
        [sx(dst.wrapping_add(4)), src4, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        PATH_DATA_READ_FLOAT,
        [
            sx(dst.wrapping_add(8)),
            sx((src_full as u32).wrapping_add(8)),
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
        PATH_DATA_READ_FLOAT,
        [
            sx(dst.wrapping_add(0xc)),
            sx((src_full as u32).wrapping_add(0xc)),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

// --- Path_FindMarkerBoundary (0x269f18). ------------------------------------------------------

/// `Vec4* Path_FindMarkerBoundary(Vec4* out, void* path, const float* dist)` (0x269f18): scan
/// the 0x10-byte event entries overlapping the current distance, update the upper/lower clamps
/// for the jump/reset-zone types against `dist + 50.0f`, write the chosen distance back (the
/// upper clamp when `lo == *dist`, otherwise `lo`), then evaluate the path with
/// `Path_GetPointAtDistance(out, path, 0)` at that distance and return the whole `out`.
pub fn path_find_marker_boundary(
    c: &mut Cpu,
    out_full: u64,
    path_full: u64,
    dist_ptr: u32,
) -> R<u64> {
    // The distance and the output are usually a rider's own path fields.
    c.lend_at(&[dist_ptr, out_full as u32], |c| -> R<u64> {
        let path = path_full as u32;
        let dist = rdf(c, dist_ptr);
        let chosen = marker_distance(c, path, dist);
        wrf(c, dist_ptr, chosen);
        c.f[12] = chosen.0;
        // The callee reads the path.
        c.peek_at(&[path], |c| {
            call_full(
                c,
                PATH_GET_POINT_AT_DISTANCE,
                [out_full, path_full, 0, 0, 0, 0, 0, 0],
            )
        })?;
        Ok(out_full)
    })
}

/// The owned core of `Path_FindMarkerBoundary` for a distance given by value (a typed caller
/// passes its rider's field): the chosen distance (what the old body wrote back) and the path's
/// point at it (what `Path_GetPointAtDistance` wrote to `out`). Pure: it writes nothing.
pub fn path_find_marker_boundary_value(c: &mut Cpu, path: u32, dist: f32) -> (f32, [f32; 4]) {
    let chosen = marker_distance(c, path, FpuF32(dist.to_bits()));
    let (point, _) = crate::bxstringctor_3::path_get_point_at_distance_value(c, path, chosen);
    (f32::from_bits(chosen.0), point)
}

/// The scan of `Path_FindMarkerBoundary`: the distance it settles on from `t_in`.
fn marker_distance(c: &mut Cpu, path: u32, t_in: FpuF32) -> FpuF32 {
    let fifty = FpuF32(0x4248_0000);
    let (count, events) = read_path(c, path, |p| (sx(p.num_events as u32), p.events));
    let mut upper = t_in + fifty;
    let mut lower = upper;
    if (count as i64) > 0 {
        let mut entries = events;
        let mut remaining = count;
        loop {
            let lo = rdf(c, entries.wrapping_add(RANGE_LO));
            if !t_in.lt(lo) {
                let hi = rdf(c, entries.wrapping_add(RANGE_HI));
                if !hi.lt(t_in) {
                    let ty = rd32(c, entries.wrapping_add(RANGE_TYPE));
                    if ty == PE_JUMP {
                        upper = hi.max(upper);
                    } else if ty == PE_RESET_ZONE_START {
                        lower = lo.min(lower);
                    } else if ty == PE_RESET_ZONE_END {
                        lower = hi.max(lower);
                    }
                }
            }
            remaining = sx((remaining as u32).wrapping_sub(1));
            entries = sx(entries.wrapping_add(RANGE_STRIDE)) as u32;
            if remaining == 0 {
                break;
            }
        }
    }
    // The old body read `*dist` again here; nothing between wrote it.
    if lower.eq_s(t_in) { upper } else { lower }
}

// --- Path_ReadTrackField (0x26a070). ----------------------------------------------------------

/// `void Path_ReadTrackField(void* self, const void* src, int already_read)` (0x26a070): copy a
/// float into `self + 0x38` unless the whole 64-bit flag is nonzero.
pub fn path_read_track_field(c: &mut Cpu, this: u32, src_full: u64, supplied_full: u64) -> R<()> {
    if supplied_full == 0 {
        let dst = sx(this.wrapping_add(0x38));
        // The callee writes the track path's base distance.
        c.lend_at(&[dst as u32], |c| {
            call_full(c, PATH_DATA_READ_FLOAT, [dst, src_full, 0, 0, 0, 0, 0, 0])
        })?;
    }
    Ok(())
}

// --- Path_QueryEventsReversed (0x26a090). -----------------------------------------------------

/// `int Path_QueryEventsReversed(void* path, void* out, int max, float a, float b)`
/// (0x26a090): query the events in `[base - a, base - b]` where `base = path->field_0x38`.
pub fn path_query_events_reversed(
    c: &mut Cpu,
    path_full: u64,
    out_full: u64,
    max_full: u64,
    a: FpuF32,
    b: FpuF32,
) -> R<u64> {
    let path = path_full as u32;
    let base = base_time(c, path);
    let hi = base - b;
    let lo = base - a;
    c.f[13] = hi.0;
    c.f[12] = lo.0;
    // The callee reads the path.
    c.peek_at(&[path], |c| {
        call_full(
            c,
            PATH_QUERY_EVENTS,
            [path_full, out_full, max_full, 0, 0, 0, 0, 0],
        )
    })
}

/// The owned core of `Path_QueryEventsReversed` for typed callers that need the records
/// (`[type, value, lo, hi]` words): the same range `[base - a, base - b]`, answered by
/// [`crate::bxstringctor_3::path_query_events_value`] instead of through a guest buffer. The
/// adapter above keeps the by-address call to `Path_QueryEvents` for register-level callers.
pub fn path_query_events_reversed_value(
    c: &mut Cpu,
    path: u32,
    max_full: u64,
    a: FpuF32,
    b: FpuF32,
) -> Vec<[u32; 4]> {
    let base = base_time(c, path);
    let hi = base - b;
    let lo = base - a;
    crate::bxstringctor_3::path_query_events_value(c, path, max_full, lo, hi)
}

// --- Path_HasEventInRangeReversed (0x26a0b8). -------------------------------------------------

/// `int Path_HasEventInRangeReversed(void* path, float a, float b)` (0x26a0b8): clamp the
/// reversed range `[a >= 0 ? base - a : 0, b < 0 ? Path_GetLength(path) : base - b]` and ask
/// `Path_HasEventInRange(path, lo, hi)`.
pub fn path_has_event_in_range_reversed(
    c: &mut Cpu,
    path_full: u64,
    a: FpuF32,
    b: FpuF32,
) -> R<u64> {
    let path = path_full as u32;
    let base = base_time(c, path);
    let lo = if FpuF32::ZERO.le(a) {
        base - a
    } else {
        FpuF32::ZERO
    };
    let hi = if b.lt(FpuF32::ZERO) {
        // The callee reads the path.
        c.peek_at(&[path], |c| {
            call_full(c, PATH_GET_LENGTH, [path_full, 0, 0, 0, 0, 0, 0, 0])
        })?;
        FpuF32(c.f[0])
    } else {
        base - b
    };
    c.f[12] = lo.0;
    c.f[13] = hi.0;
    // The callee reads the path.
    c.peek_at(&[path], |c| {
        call_full(c, PATH_HAS_EVENT_IN_RANGE, [path_full, 0, 0, 0, 0, 0, 0, 0])
    })
}

// --- Path_ReadSegment (0x26a338). -------------------------------------------------------------

/// `void Path_ReadSegment(void* unused, const void* src, void* dst)` (0x26a338): copy the
/// segment's three direction floats and its length from `src` to `dst` through the two
/// PathData_Read helpers; returns the second helper's whole `v0`.
pub fn path_read_segment(c: &mut Cpu, src_full: u64, dst_full: u64) -> R<u64> {
    call_full(
        c,
        PATH_DATA_READ_VEC3,
        [dst_full, src_full, dst_full, 0, 0, 0, 0, 0],
    )?;
    let dst_len = sx((dst_full as u32).wrapping_add(0x0c));
    let src_len = sx((src_full as u32).wrapping_add(0x0c));
    call_full(
        c,
        PATH_DATA_READ_FLOAT,
        [dst_len, src_len, dst_full, 0, 0, 0, 0, 0],
    )
}

// --- Path_GetClosestPoint (0x26a428) and Path_GetClosestPointFrom (0x26a638). ---------------

/// The nearest point of a path to a point given by value: what the closest-point searches return
/// and store.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClosestPoint {
    /// The distance along the path of the nearest point (`f0`).
    pub along: FpuF32,
    /// The distance from the point to it (`*dist`, and `f1`): in the xy plane, also when the
    /// search compares in four lanes.
    pub dist: FpuF32,
    /// The nearest point (`*out`), when one was nearer than the search's far limit.
    pub point: Option<[f32; 4]>,
}

/// `float Path_GetClosestPoint(Path* path, Vec4* point, Vec4* out, float* dist, int flat)`
/// (0x26a428): walk the path segments, projecting the point onto each (xy when the whole 64-bit
/// `flat` lane is nonzero, otherwise the four-lane VU dot product), keep the nearest point and
/// its distance along the path, write the point on each improvement and the distance at the
/// end. Returns the best distance along the path in `f0` (and leaves it in `f1` with `*dist`).
pub fn path_get_closest_point(
    c: &mut Cpu,
    path: u32,
    point: u32,
    out: u32,
    dist_ptr: u32,
    flat_full: u64,
) -> FpuF32 {
    // The point and the outputs are usually a rider's own fields (`position`, `path_pos`,
    // `path_dist_xy`). The point is read again per segment: `out` may be it.
    c.lend_at(&[point, out, dist_ptr], |c| {
        let (along, dist) = closest_point_with(
            c,
            path,
            flat_full != 0,
            |c| rdq(c, point),
            |c, q| wrq(c, out, q),
        );
        c.f[1] = dist.0;
        wrf(c, dist_ptr, dist);
        along
    })
}

/// The owned core of `Path_GetClosestPoint` for a point given by value (a typed caller passes
/// its rider's `position`). Pure: it writes nothing.
pub fn path_get_closest_point_value(
    c: &mut Cpu,
    path: u32,
    point: [f32; 4],
    flat: bool,
) -> ClosestPoint {
    let p = point.map(|x| VuF32(x.to_bits()));
    let mut best = None;
    let (along, dist) = closest_point_with(c, path, flat, |_| p, |_, q| best = Some(q));
    ClosestPoint {
        along,
        dist,
        point: best.map(|q: [VuF32; 4]| q.map(|w| f32::from_bits(w.0))),
    }
}

/// One segment's projection: the clamped distance along it, the raw projection, the candidate
/// point and its squared distance from `p` (xy, or the four lanes).
fn project_segment(
    p: [VuF32; 4],
    pos: [VuF32; 4],
    dir: [VuF32; 4],
    len: FpuF32,
    flat: bool,
) -> (FpuF32, FpuF32, [VuF32; 4], FpuF32) {
    let zero = FpuF32::ZERO;
    let delta = vsub(p, pos);
    let proj = if flat {
        let a = FpuF32(delta[0].0) * FpuF32(dir[0].0);
        let b = FpuF32(delta[1].0) * FpuF32(dir[1].0);
        a + b
    } else {
        FpuF32(vdot4(delta, dir).0)
    };
    let t = if zero.le(proj) { proj.min(len) } else { zero };
    let candidate = vadd(pos, vscale(dir, VuF32(t.0)));
    let delta2 = vsub(p, candidate);
    let dist2 = if flat {
        xy_square(delta2)
    } else {
        FpuF32(vdot4(delta2, delta2).0)
    };
    (t, proj, candidate, dist2)
}

/// The squared xy length of `d` (FPU `mul.s`/`add.s` order).
fn xy_square(d: [VuF32; 4]) -> FpuF32 {
    let rx = FpuF32(d[0].0);
    let ry = FpuF32(d[1].0);
    let rx2 = rx * rx;
    let ry2 = ry * ry;
    rx2 + ry2
}

/// A segment's direction (`w = 0`) and length.
fn segment(c: &mut Cpu, segments: u32, index: u64) -> ([VuF32; 4], FpuF32) {
    let seg = segments.wrapping_add((index as u32).wrapping_shl(4));
    let dir = [
        VuF32(rd32(c, seg)),
        VuF32(rd32(c, seg.wrapping_add(4))),
        VuF32(rd32(c, seg.wrapping_add(8))),
        VuF32::ZERO,
    ];
    (dir, rdf(c, seg.wrapping_add(0x0c)))
}

/// The search of `Path_GetClosestPoint`: `point(c)` reads the point where the old body loaded
/// it (once per segment), `improve(c, q)` takes each nearer point where the old body stored it.
/// Returns the distance along the path and the xy distance.
fn closest_point_with(
    c: &mut Cpu,
    path: u32,
    flat: bool,
    mut point: impl FnMut(&mut Cpu) -> [VuF32; 4],
    mut improve: impl FnMut(&mut Cpu, [VuF32; 4]),
) -> (FpuF32, FpuF32) {
    let mut pos = path_start(c, path);
    let (count0, nodes0) = path_nodes(c, path);
    let far = rdf(c, (c.g[GP][0] as u32).wrapping_sub(GP_PATH_FAR));
    let mut index: u64 = 0;
    let mut best_search = far;
    let mut best_out = FpuF32::ZERO;
    let mut best_t = FpuF32::ZERO;
    let mut along = FpuF32::ZERO;
    if (count0 as i64) > 0 {
        let mut segments = nodes0;
        loop {
            let (dir, len) = segment(c, segments, index);
            let p = point(c);
            let (t, _, candidate, dist2) = project_segment(p, pos, dir, len, flat);
            if dist2.lt(best_search) {
                best_search = dist2;
                best_out = if flat {
                    dist2
                } else {
                    xy_square(vsub(p, candidate))
                };
                best_t = along + t;
                improve(c, candidate);
            }
            index = sx((index as u32).wrapping_add(1));
            along = along + len;
            pos = vadd(pos, vscale(dir, VuF32(len.0)));
            let (count_now, nodes_now) = path_nodes(c, path);
            if (index as i64) >= (count_now as i64) {
                break;
            }
            segments = nodes_now;
        }
    }
    (best_t, best_out.sqrt())
}

/// `float Path_GetClosestPointFrom(Path* path, Vec4* point, Vec4* out, float* dist,
/// PathCursor* cursor, int flat)` (0x26a638): the cursor-aware closest-point search. A cursor
/// with a nonnegative `NodeID` starts at that segment/Param with its saved Pos and a
/// `Param + window` limit; otherwise the search starts at the path start. On each improvement,
/// writes the candidate to `out` and the current segment start, Param and NodeID to `cursor`;
/// stops early when a cached search hits an unclamped projection or passes the window.
pub fn path_get_closest_point_from(
    c: &mut Cpu,
    path: u32,
    point: u32,
    out: u32,
    dist_ptr: u32,
    cursor: u32,
    flat_full: u64,
) -> FpuF32 {
    // As in `path_get_closest_point`; the cursor is a `PathIntersectInfo`, the rider's typed
    // object or a caller's bytes.
    c.lend_at(&[point, out, dist_ptr], |c| {
        let (along, dist) = closest_point_from_with(
            c,
            path,
            cursor,
            flat_full != 0,
            |c| rdq(c, point),
            |c, q| wrq(c, out, q),
        );
        c.f[1] = dist.0;
        wrf(c, dist_ptr, dist);
        along
    })
}

/// The owned core of `Path_GetClosestPointFrom` for a point given by value (a typed caller
/// passes its rider's `position`). It writes only the cursor (a `PathIntersectInfo`, typed
/// through its helpers), as the old body did on each improvement.
pub fn path_get_closest_point_from_value(
    c: &mut Cpu,
    path: u32,
    point: [f32; 4],
    cursor: u32,
    flat: bool,
) -> ClosestPoint {
    let p = point.map(|x| VuF32(x.to_bits()));
    let mut best = None;
    let (along, dist) =
        closest_point_from_with(c, path, cursor, flat, |_| p, |_, q| best = Some(q));
    ClosestPoint {
        along,
        dist,
        point: best.map(|q: [VuF32; 4]| q.map(|w| f32::from_bits(w.0))),
    }
}

/// The search of `Path_GetClosestPointFrom`, with `point` and `improve` as in
/// [`closest_point_with`] (`improve` runs before the cursor is written, as the old stores did).
fn closest_point_from_with(
    c: &mut Cpu,
    path: u32,
    cursor: u32,
    flat: bool,
    mut point: impl FnMut(&mut Cpu) -> [VuF32; 4],
    mut improve: impl FnMut(&mut Cpu, [VuF32; 4]),
) -> (FpuF32, FpuF32) {
    let seg_in = read_path_info(c, cursor, |p| p.node_id) as i64 as u64;
    let far = rdf(c, (c.g[GP][0] as u32).wrapping_sub(GP_PATH_FAR_FROM));
    let cached = ((seg_in as u32) as i32) >= 0;
    let mut best_t = FpuF32::ZERO;
    let mut best_out = FpuF32::ZERO;
    let mut best_search = far;
    let mut along: FpuF32;
    let limit: FpuF32;
    let mut seg: u64;
    let mut pos: [VuF32; 4];
    if cached {
        let (param, saved) = read_path_info(c, cursor, |p| (FpuF32(p.param), p.pos));
        seg = seg_in;
        pos = saved.map(VuF32);
        let window = rdf(c, (c.g[GP][0] as u32).wrapping_sub(GP_PATH_WINDOW));
        along = param;
        limit = param + window;
    } else {
        seg = 0;
        along = best_t;
        limit = best_search;
        pos = path_start(c, path);
    }
    let (count0, nodes0) = path_nodes(c, path);
    if (seg as i64) < (count0 as i64) {
        let mut segments = nodes0;
        loop {
            let (dir, len) = segment(c, segments, seg);
            let p = point(c);
            let (t, proj, candidate, dist2) = project_segment(p, pos, dir, len, flat);
            if dist2.lt(best_search) {
                best_search = dist2;
                best_out = if flat {
                    dist2
                } else {
                    xy_square(vsub(p, candidate))
                };
                best_t = along + t;
                improve(c, candidate);
                with_path_info(c, cursor, |p| {
                    p.pos = pos.map(|w| w.0);
                    p.param = along.0;
                    p.node_id = seg as u32 as i32;
                });
                if cached && t.eq_s(proj) {
                    break;
                }
            }
            if limit.lt(along) {
                break;
            }
            seg = sx((seg as u32).wrapping_add(1));
            along = along + len;
            pos = vadd(pos, vscale(dir, VuF32(len.0)));
            let (count_now, nodes_now) = path_nodes(c, path);
            if (seg as i64) >= (count_now as i64) {
                break;
            }
            segments = nodes_now;
        }
    }
    (best_t, best_out.sqrt())
}

// --- Path_GetDirAtDistance (0x26a8b8). --------------------------------------------------------

/// `Vec4* Path_GetDirAtDistance(Vec4* out, Path* path, float t)` (0x26a8b8): walk the segments
/// subtracting each length from `t` until `t <= len` or the last segment is reached, copy that
/// segment's direction into `out` with `w = 0`, and return the whole incoming `out`.
pub fn path_get_dir_at_distance(c: &mut Cpu, out_full: u64, path: u32, t: FpuF32) -> u64 {
    let out = out_full as u32;
    let mut i: u32 = 0;
    let mut t = t;
    loop {
        let (count, segs) = path_nodes(c, path);
        let count_minus_one = sx((count as u32).wrapping_sub(1));
        let last = sx(i) == count_minus_one;
        let seg = segs.wrapping_add((sx(i) as u32).wrapping_shl(4));
        let mut selected = last;
        if !last {
            let len = rdf(c, seg.wrapping_add(0x0c));
            if t.le(len) {
                selected = true;
            } else {
                t = t - len;
            }
        }
        if selected {
            let dx = rdf(c, seg);
            wrf(c, out, dx);
            let dy = rdf(c, seg.wrapping_add(0x04));
            wrf(c, out.wrapping_add(0x04), dy);
            let dz = rdf(c, seg.wrapping_add(0x08));
            wr32(c, out.wrapping_add(0x0c), 0);
            wrf(c, out.wrapping_add(0x08), dz);
            break;
        }
        i = i.wrapping_add(1);
        if event_due(c) {
            deliver_event_here(c, DIR_LOOP_HEAD);
        }
    }
    c.f[12] = t.0;
    out_full
}

// --- Path_BoundsDistance (0x26a9b0). ----------------------------------------------------------

/// `float Path_BoundsDistance(const Box* box, const Vec3* p)` (0x26a9b0): per-axis distance
/// from `p` to the AABB (min xyz at `+0x1c/+0x20/+0x24`, max xyz at `+0x28/+0x2c/+0x30`),
/// returning the largest of the three axis distances in `f0` (and leaving the last `p.z` in
/// `f1`).
pub fn path_bounds_distance(c: &mut Cpu, box_full: u64, p_full: u64) -> FpuF32 {
    // The point is usually a rider's own position.
    let at = p_full as u32;
    let p = c.peek_at(&[at], |c| {
        [0, 4, 8].map(|o| f32::from_bits(rd32(c, at.wrapping_add(o))))
    });
    c.f[1] = p[2].to_bits();
    path_bounds_distance_value(c, box_full as u32, p)
}

/// The owned core of `Path_BoundsDistance` for a point given by value (a typed caller passes its
/// rider's `position`; the find-near passes call it per record).
pub fn path_bounds_distance_value(c: &mut Cpu, path: u32, p: [f32; 3]) -> FpuF32 {
    let (min, max) = read_path(c, path, |r| {
        (
            r.min_bound.map(FpuF32::from_f32),
            r.max_bound.map(FpuF32::from_f32),
        )
    });
    // One axis: below the minimum, above the maximum, or inside (0).
    let axis = |k: usize| {
        let v = FpuF32(p[k].to_bits());
        if v.lt(min[k]) {
            min[k] - v
        } else if max[k].lt(v) {
            v - max[k]
        } else {
            FpuF32::ZERO
        }
    };
    let (f3, f4, mut f0) = (axis(0), axis(1), axis(2));
    if f4.lt(f3) {
        if !f3.lt(f0) {
            f0 = f3;
        }
    } else if !f4.lt(f0) {
        f0 = f4;
    }
    f0
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_csetup_man_client_recv_msg11(c: &mut Cpu) {
    adapt(c, e_csetup_man_client_recv_msg11)
}

fn e_csetup_man_client_recv_msg11(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(csetup_man_client_recv_msg11(c, a.w(0), a.w(1))?))
}

fn a_csetup_man_client_recv_msg12(c: &mut Cpu) {
    adapt(c, e_csetup_man_client_recv_msg12)
}

fn e_csetup_man_client_recv_msg12(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(csetup_man_client_recv_msg12(c, a.w(0), a.w(1))?))
}

fn a_csetup_man_client_recv_msg13(c: &mut Cpu) {
    adapt(c, e_csetup_man_client_recv_msg13)
}

fn e_csetup_man_client_recv_msg13(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(csetup_man_client_recv_msg13(c, a.w(0), a.w(1))?))
}

fn a_net_event_fd_clone(c: &mut Cpu) {
    adapt(c, e_net_event_fd_clone)
}

fn e_net_event_fd_clone(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(net_event_fd_clone(c, a.d(0))?))
}

fn a_net_event_fe_clone(c: &mut Cpu) {
    adapt(c, e_net_event_fe_clone)
}

fn e_net_event_fe_clone(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(net_event_fe_clone(c, a.d(0))?))
}

fn a_path_read_a_i_field(c: &mut Cpu) {
    adapt(c, e_path_read_a_i_field)
}

fn e_path_read_a_i_field(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(path_read_a_i_field(c, a.w(0), a.d(1), a.d(2))?))
}

fn a_path_find_marker_boundary(c: &mut Cpu) {
    adapt(c, e_path_find_marker_boundary)
}

fn e_path_find_marker_boundary(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(path_find_marker_boundary(
        c,
        a.d(0),
        a.d(1),
        a.w(2),
    )?))
}

fn a_path_read_track_field(c: &mut Cpu) {
    adapt(c, e_path_read_track_field)
}

fn e_path_read_track_field(c: &mut Cpu, a: &Args) -> Done {
    path_read_track_field(c, a.w(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_path_query_events_reversed(c: &mut Cpu) {
    adapt(c, e_path_query_events_reversed)
}

fn e_path_query_events_reversed(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(path_query_events_reversed(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.f(0),
        a.f(1),
    )?))
}

fn a_path_has_event_in_range_reversed(c: &mut Cpu) {
    adapt(c, e_path_has_event_in_range_reversed)
}

fn e_path_has_event_in_range_reversed(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(path_has_event_in_range_reversed(
        c,
        a.d(0),
        a.f(0),
        a.f(1),
    )?))
}

fn a_path_read_event(c: &mut Cpu) {
    adapt(c, e_path_read_event)
}

fn e_path_read_event(c: &mut Cpu, a: &Args) -> Done {
    path_read_event(c, a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_path_read_segment(c: &mut Cpu) {
    adapt(c, e_path_read_segment)
}

fn e_path_read_segment(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(path_read_segment(c, a.d(1), a.d(2))?))
}

fn a_path_get_closest_point(c: &mut Cpu) {
    adapt(c, e_path_get_closest_point)
}

fn e_path_get_closest_point(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(path_get_closest_point(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.d(4),
    )))
}

fn a_path_get_closest_point_from(c: &mut Cpu) {
    adapt(c, e_path_get_closest_point_from)
}

fn e_path_get_closest_point_from(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(path_get_closest_point_from(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
        a.d(5),
    )))
}

fn a_path_get_dir_at_distance(c: &mut Cpu) {
    adapt(c, e_path_get_dir_at_distance)
}

fn e_path_get_dir_at_distance(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(path_get_dir_at_distance(
        c,
        a.d(0),
        a.w(1),
        a.f(0),
    )))
}

fn a_path_bounds_distance(c: &mut Cpu) {
    adapt(c, e_path_bounds_distance)
}

fn e_path_bounds_distance(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(path_bounds_distance(c, a.d(0), a.d(1))))
}

/// The replacements of this unit: (address, adapter, name).
/// Path_FindMarkerBoundary called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_find_marker_boundary(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00269f18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_find_marker_boundary)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            x2 as u64,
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
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = path_find_marker_boundary(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1), x2);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Path_GetDirAtDistance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_get_dir_at_distance(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026a8b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_get_dir_at_distance)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let v = path_get_dir_at_distance(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            x1,
            ssx3_game_base::ps2f::FpuF32(f0),
        );
        done_u64(c, ra, Ok(v));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0026_9b90,
        a_csetup_man_client_recv_msg11,
        "cSetupMan_ClientRecvMsg11",
    ),
    (
        0x0026_9c40,
        a_csetup_man_client_recv_msg12,
        "cSetupMan_ClientRecvMsg12",
    ),
    (
        0x0026_9cf0,
        a_csetup_man_client_recv_msg13,
        "cSetupMan_ClientRecvMsg13",
    ),
    (0x0026_9dc0, a_net_event_fd_clone, "NetEventFD_Clone"),
    (0x0026_9e40, a_net_event_fe_clone, "NetEventFE_Clone"),
    (0x0026_9ed8, a_path_read_a_i_field, "Path_ReadAIField"),
    (
        0x0026_9f18,
        a_path_find_marker_boundary,
        "Path_FindMarkerBoundary",
    ),
    (0x0026_a070, a_path_read_track_field, "Path_ReadTrackField"),
    (
        0x0026_a090,
        a_path_query_events_reversed,
        "Path_QueryEventsReversed",
    ),
    (
        0x0026_a0b8,
        a_path_has_event_in_range_reversed,
        "Path_HasEventInRangeReversed",
    ),
    (0x0026_a338, a_path_read_segment, "Path_ReadSegment"),
    (0x0026_a378, a_path_read_event, "Path_ReadEvent"),
    (
        0x0026_a428,
        a_path_get_closest_point,
        "Path_GetClosestPoint",
    ),
    (
        0x0026_a638,
        a_path_get_closest_point_from,
        "Path_GetClosestPointFrom",
    ),
    (
        0x0026_a8b8,
        a_path_get_dir_at_distance,
        "Path_GetDirAtDistance",
    ),
    (0x0026_a9b0, a_path_bounds_distance, "Path_BoundsDistance"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::Map;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP, fill};

    /// This module's gate word and magic (`target/gate/native/n29/gates.tsv` row
    /// `bxstringctor_2`).
    const GATE: u32 = DATA + 0x41c0;
    const MAGIC: u32 = 0x5e29_0008;

    /// This module's fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const RET_CELL: u32 = F + 0x40;
    const CFG: u32 = F + 0x80;
    const LEN_CELL: u32 = F + 0x90;
    const SELF: u32 = F + 0x100;
    const SRC: u32 = F + 0x300;
    const DST: u32 = F + 0x400;
    const MGR: u32 = F + 0x500;
    const MGR2: u32 = F + 0x600;
    const HEAD: u32 = F + 0x800;
    const NEXT: u32 = F + 0x900;
    const HEAD2: u32 = F + 0xa00;
    const NEXT2: u32 = F + 0xb00;
    const HEAD3: u32 = F + 0xc00;
    const NEXT3: u32 = F + 0xd00;
    const ALLOC_COUNT: u32 = F + 0xe00;
    const NODES: u32 = F + 0x2000;
    const PATH: u32 = F + 0x4000;
    /// Path fields (`cTrackPath`/`cPath`), as the fixtures write them.
    const PATH_COUNT: u32 = 0x08;
    const PATH_START_X: u32 = 0x0c;
    const PATH_START_Y: u32 = 0x10;
    const PATH_START_Z: u32 = 0x14;
    const PATH_SEGMENTS: u32 = 0x18;
    const PATH_BASE_TIME: u32 = 0x38;
    const RANGE_COUNT: u32 = 0x00;
    const RANGE_ENTRIES: u32 = 0x04;
    const POINT: u32 = F + 0x4400;
    const OUT: u32 = F + 0x4440;
    const DIST: u32 = F + 0x4480;
    const CURSOR: u32 = F + 0x4500;
    const SEGS: u32 = F + 0x5000;
    const ENTRIES: u32 = F + 0x6000;
    const LIST: u32 = F + 0x6800;
    const QUERY_OUT: u32 = F + 0x6900;
    const BOX: u32 = F + 0x7000;
    const PVEC: u32 = F + 0x7040;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    /// Allocation fake: returns `NODES + 0x100 * (call & 7)` (optionally carrying random high
    /// bits from RET_CELL when CFG bit 3 is set) and mutates the manager head / gp slot on call
    /// 0 (or call 1 when CFG bit 2 is set) so read order shows in RAM.
    fn fake_alloc_body(c: &mut Cpu) {
        let n = c.bus.read32(ALLOC_COUNT);
        c.bus.write32(ALLOC_COUNT, n.wrapping_add(1));
        let cfg = c.bus.read32(CFG);
        let when = if cfg & 4 != 0 { 1 } else { 0 };
        if n == when {
            if cfg & 1 != 0 {
                let next_head = if cfg & 2 != 0 { HEAD3 } else { HEAD2 };
                c.bus.write32(MGR.wrapping_add(MGR_LIST_HEAD), next_head);
            }
            if cfg & 2 != 0 {
                c.bus
                    .write32(GAME_GP.wrapping_sub(GP_SETUP_MANAGER_NEG), MGR2);
            }
        }
        let base = NODES.wrapping_add(0x100 * (n & 7));
        let p = if cfg & 8 != 0 {
            (c.bus.read64(RET_CELL) & 0xffff_ffff_0000_0000) | base as u64
        } else {
            sx(base)
        };
        answer(c, p);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| fake_alloc_body(c);
        fake_read_vec3 s07 OVERRIDE_0026BA48 f_0026ba48__generated |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_read_int s07 OVERRIDE_0026BA68 f_0026ba68__generated |c| {
            // A copy into the caller's stack (`Path_ReadEvent`'s private key word) is real: the old
            // body reads the key back from there.
            let (dst, src) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            if (SP.wrapping_sub(0x4000)..SP).contains(&dst) {
                let w = load_raw_u32(c, src);
                c.bus.write32(dst, w);
            }
            let v = c.bus.read64(RET_CELL);
            answer(c, v)
        };
        fake_read_float s07 OVERRIDE_0026BA88 f_0026ba88__generated |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_query_events s07 OVERRIDE_0026AA80 f_0026aa80__generated |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_get_point s07 OVERRIDE_0026AB20 f_0026ab20__generated |c| {
            let out = c.g[A0][0] as u32;
            let v = c.bus.read64(RET_CELL);
            c.bus.write64(out, v);
            c.bus.write64(out.wrapping_add(8), v.rotate_left(17));
            answer(c, c.g[A0][0])
        };
        fake_get_length s07 OVERRIDE_0026AC48 f_0026ac48__generated |c| {
            c.f[0] = c.bus.read32(LEN_CELL);
            let v = c.bus.read64(RET_CELL);
            answer(c, v)
        };
        fake_has_event s07 OVERRIDE_0026AC88 f_0026ac88__generated |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
    }

    macro_rules! pair {
        ($new:ident, $adapter:ident) => {
            fn $new(c: &mut Cpu) {
                $adapter(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_f0 {
        ($new:ident, $adapter:ident) => {
            fn $new(c: &mut Cpu) {
                $adapter(c);
                c.bus.write32(RESULT, c.f[0]);
                c.bus.write32(RESULT + 4, c.f[1]);
            }
        };
    }

    fn setup_msg(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        arm(c);
        fill(c, &mut r, SELF, 0x20);
        fill(c, &mut r, SRC, 0x20);
        fill(c, &mut r, MGR, 0x20);
        fill(c, &mut r, MGR2, 0x20);
        fill(c, &mut r, HEAD, 0x20);
        fill(c, &mut r, NEXT, 0x20);
        fill(c, &mut r, HEAD2, 0x20);
        fill(c, &mut r, NEXT2, 0x20);
        fill(c, &mut r, HEAD3, 0x20);
        fill(c, &mut r, NEXT3, 0x20);
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_SETUP_MANAGER_NEG), MGR);
        c.bus.write32(MGR.wrapping_add(MGR_LIST_HEAD), HEAD);
        c.bus.write32(MGR2.wrapping_add(MGR_LIST_HEAD), HEAD2);
        c.bus.write32(HEAD.wrapping_add(4), NEXT);
        c.bus.write32(HEAD2.wrapping_add(4), NEXT2);
        c.bus.write32(HEAD3.wrapping_add(4), NEXT3);
        c.bus.write32(ALLOC_COUNT, 0);
        c.bus.write32(CFG, seed & 7);
        c.bus.write64(RET_CELL, full64(&mut r));
        c.g[A0][0] = high_bits(&mut r) | SELF as u64;
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
        r
    }

    fn setup_clone(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        arm(c);
        fill(c, &mut r, SELF, 0x20);
        c.bus.write32(ALLOC_COUNT, 0);
        c.bus.write32(CFG, 8);
        let hi = if seed % 2 == 0 {
            0xdead_beefu64 << 32
        } else {
            (r.next_u32() as u64) << 32
        };
        c.bus.write64(RET_CELL, hi | 0x1234_5678);
        c.g[A0][0] = high_bits(&mut r) | SELF as u64;
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
        r
    }

    // --- cSetupMan_ClientRecvMsg11 (0x269b90). -------------------------------------------------
    // Branches: two allocations (CFG modes 0..7 mutate the manager head / gp slot on call 0 or
    // 1, head2/head3), whole-64 self high bits ignored, payload low word stored, message kind
    // 0xfd / vtable 0x4813e0 / extra 0, list splice and returned sx(head).

    pair!(new_msg11, a_csetup_man_client_recv_msg11);

    #[test]
    fn csetup_man_client_recv_msg11_boundary() {
        fakes::boundary(new_msg11, 64, &|c, seed| {
            setup_msg(c, seed, 0x0026_9b90);
        });
    }

    // --- cSetupMan_ClientRecvMsg12 (0x269c40). -------------------------------------------------
    // Same shared body with kind 0xfe, vtable 0x4813c0, extra 1.

    pair!(new_msg12, a_csetup_man_client_recv_msg12);

    #[test]
    fn csetup_man_client_recv_msg12_boundary() {
        fakes::boundary(new_msg12, 64, &|c, seed| {
            setup_msg(c, seed, 0x0026_9c40);
        });
    }

    // --- cSetupMan_ClientRecvMsg13 (0x269cf0). -------------------------------------------------
    // Same shared body with kind 0xfe, vtable 0x4813c0, extra 0.

    pair!(new_msg13, a_csetup_man_client_recv_msg13);

    #[test]
    fn csetup_man_client_recv_msg13_boundary() {
        fakes::boundary(new_msg13, 64, &|c, seed| {
            setup_msg(c, seed, 0x0026_9cf0);
        });
    }

    // --- NetEventFD_Clone (0x269dc0). ----------------------------------------------------------
    // Branches: one allocation; whole-64 returned pointer high bits (CFG bit 3 from RET_CELL),
    // `self->value` read at +8 after the allocation and copied to the new node; kind 0xfd,
    // vtable 0x4813e0.

    pair!(new_net_fd, a_net_event_fd_clone);

    #[test]
    fn net_event_fd_clone_boundary() {
        fakes::boundary(new_net_fd, 48, &|c, seed| {
            setup_clone(c, seed, 0x0026_9dc0);
        });
    }

    // --- NetEventFE_Clone (0x269e40). ----------------------------------------------------------
    // Same clone body with kind 0xfe and vtable 0x4813c0.

    pair!(new_net_fe, a_net_event_fe_clone);

    #[test]
    fn net_event_fe_clone_boundary() {
        fakes::boundary(new_net_fe, 48, &|c, seed| {
            setup_clone(c, seed, 0x0026_9e40);
        });
    }

    // --- Path_ReadAIField (0x269ed8). ----------------------------------------------------------
    // Branches: id 0x64 -> call with self+0x38, id 0x65 -> call with self+0x3c, other ids
    // (including a whole-64 value whose low word is 0x64) -> no call and v0=0x65; whole src
    // and id lanes forwarded; callee's whole v0 returned.

    pair!(new_read_ai, a_path_read_a_i_field);

    #[test]
    fn path_read_a_i_field_boundary() {
        fakes::boundary(new_read_ai, 80, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_9ed8, 0);
            c.pc = 0x0026_9ed8;
            arm(c);
            fill(c, &mut r, SELF, 0x20);
            fill(c, &mut r, SRC, 0x20);
            c.bus.write64(RET_CELL, full64(&mut r));
            let ids = [
                0x64u64,
                0x65,
                0x63,
                0x66,
                0,
                1,
                0x8000_0000_0000_0064,
                0x1_0000_0065,
            ];
            let id = ids[(seed % 8) as usize];
            c.g[A0][0] = high_bits(&mut r) | SELF as u64;
            c.g[A1][0] = if seed % 3 == 0 {
                full64(&mut r)
            } else {
                high_bits(&mut r) | SRC as u64
            };
            c.g[A2][0] = id;
            c.g[A3][0] = 0;
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- Path_FindMarkerBoundary (0x269f18). ---------------------------------------------------
    // Branches: count <= 0 (-1, 0) skips the entry scan; positive counts scan 1..4 entries with
    // skip-low, skip-high, jump (hi max), reset-start (lo min), reset-end (lo max) and unknown
    // types; final lower == *dist (writes upper) vs not equal (writes lower); distance update
    // and the Path_GetPointAtDistance call args (whole out/path, a2=0, f12=chosen, f13 kept).

    pair!(new_marker, a_path_find_marker_boundary);

    /// The `Path_FindMarkerBoundary` fixture; `value`: the real `Path_GetPointAtDistance` (a
    /// path with 0..3 segments) in place of the fake.
    fn marker_setup(c: &mut Cpu, seed: u32, value: bool) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_9f18, 0);
        c.pc = 0x0026_9f18;
        // With `value`, the gate stays off: the real `Path_GetPointAtDistance` walks the path.
        if !value {
            arm(c);
        }
        fill(c, &mut r, PATH, 0x20);
        fill(c, &mut r, ENTRIES, 0x40 / 4);
        fill(c, &mut r, OUT, 0x10 / 4);
        fill(c, &mut r, DIST, 0x08 / 4);
        let t = 10.0f32.to_bits();
        c.bus.write32(DIST, t);
        let count: i32 = [-1, 0, 1, 2, 3, 4][(seed % 6) as usize];
        c.bus.write32(PATH + RANGE_COUNT, count as u32);
        c.bus.write32(PATH + RANGE_ENTRIES, ENTRIES);
        // (type, lo, hi) bit patterns around t=10 and t+50=60.
        let f = |x: f32| x.to_bits();
        let patterns: [(u32, u32, u32); 8] = [
            (PE_JUMP, f(0.0), f(80.0)),
            (PE_RESET_ZONE_START, f(5.0), f(20.0)),
            (PE_RESET_ZONE_END, f(0.0), f(70.0)),
            (0x01, f(0.0), f(20.0)),
            (PE_JUMP, f(20.0), f(80.0)),
            (PE_RESET_ZONE_START, f(0.0), f(5.0)),
            (PE_RESET_ZONE_START, f(10.0), f(20.0)),
            (PE_JUMP, f(0.0), f(10.0)),
        ];
        for i in 0..(count.max(0) as u32) {
            let p = patterns[((seed / 6) as usize + i as usize) % 8];
            let at = ENTRIES.wrapping_add(i * RANGE_STRIDE);
            c.bus.write32(at + RANGE_TYPE, p.0);
            c.bus.write32(at + RANGE_LO, p.1);
            c.bus.write32(at + RANGE_HI, p.2);
        }
        if value {
            c.bus.write32(PATH + PATH_COUNT, seed % 4);
            c.bus.write32(PATH + PATH_SEGMENTS, SEGS);
            for i in 0..4u32 {
                let seg = SEGS.wrapping_add(i * 16);
                c.bus.write32(seg, r.edge_f32());
                c.bus.write32(seg + 4, r.edge_f32());
                c.bus.write32(seg + 8, r.edge_f32());
                c.bus.write32(seg + 12, (20.0 + 10.0 * i as f32).to_bits());
            }
        }
        c.bus.write64(RET_CELL, full64(&mut r));
        c.g[A0][0] = high_bits(&mut r) | OUT as u64;
        c.g[A1][0] = high_bits(&mut r) | PATH as u64;
        c.g[A2][0] = high_bits(&mut r) | DIST as u64;
        c.g[A3][0] = 0;
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
    }

    #[test]
    fn path_find_marker_boundary_boundary() {
        fakes::boundary(new_marker, 72, &|c, seed| marker_setup(c, seed, false));
    }

    // The owned core: the typed side reads `*dist`, asks `path_find_marker_boundary_value` and
    // stores the chosen distance and the point (as the old body and its real
    // `Path_GetPointAtDistance` did). The old body's call record is not compared.
    fn new_marker_value(c: &mut Cpu) {
        let (out_full, path, dist) = (arg64(c, 0), arg(c, 1), arg(c, 2));
        let t = f32::from_bits(rd32(c, dist));
        let (chosen, point) = path_find_marker_boundary_value(c, path, t);
        wr32(c, dist, chosen.to_bits());
        wrq(c, out_full as u32, point.map(|x| VuF32(x.to_bits())));
        c.g[V0][0] = out_full;
        c.bus.write64(RESULT, out_full);
        c.pc = c.g[RA][0] as u32;
    }

    fn drop_point_at_distance(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == PATH_GET_POINT_AT_DISTANCE {
            Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    #[test]
    fn path_find_marker_boundary_value_boundary() {
        fakes::boundary_mapped(
            new_marker_value,
            72,
            &|c, seed| marker_setup(c, seed, true),
            drop_point_at_distance,
            &[],
        );
    }

    // --- Path_ReadTrackField (0x26a070). -------------------------------------------------------
    // Branches: whole-64 flag zero (call with sx(self+0x38), whole src, a2=0) vs nonzero (no
    // call, v0 remains the caller's); callee v0 returned.

    pair!(new_read_track, a_path_read_track_field);

    #[test]
    fn path_read_track_field_boundary() {
        fakes::boundary(new_read_track, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_a070, 0);
            c.pc = 0x0026_a070;
            arm(c);
            fill(c, &mut r, SELF, 0x20);
            fill(c, &mut r, SRC, 0x20);
            c.bus.write64(RET_CELL, full64(&mut r));
            let flags = [0u64, 1, 0x8000_0000_0000_0000, 0xffff_ffff_ffff_ffff, 0];
            c.g[A0][0] = high_bits(&mut r) | SELF as u64;
            c.g[A1][0] = if seed % 3 == 0 {
                high_bits(&mut r) | SRC as u64
            } else {
                full64(&mut r)
            };
            c.g[A2][0] = flags[(seed % 5) as usize];
            c.g[A3][0] = 0;
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- Path_QueryEventsReversed (0x26a090). --------------------------------------------------
    // Straight-line: base at path+0x38 read, f13 = base - b then f12 = base - a in that order,
    // whole path/out/max lanes forwarded, callee's whole v0 returned.

    pair!(new_query_rev, a_path_query_events_reversed);

    #[test]
    fn path_query_events_reversed_boundary() {
        fakes::boundary(new_query_rev, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_a090, 0);
            c.pc = 0x0026_a090;
            arm(c);
            fill(c, &mut r, PATH, 0x40 / 4);
            fill(c, &mut r, LIST, 0x10 / 4);
            fill(c, &mut r, QUERY_OUT, 0x20 / 4);
            c.bus.write32(PATH + PATH_BASE_TIME, r.edge_f32());
            c.bus.write64(RET_CELL, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r) | PATH as u64;
            c.g[A1][0] = high_bits(&mut r) | QUERY_OUT as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = 0;
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- Path_QueryEventsReversed, the owned core. ---------------------------------------------
    // The old body runs for real, its `Path_QueryEvents` call (0x26aa80, real generated code,
    // not a fake: the gate is off) mapped out of the comparison; the typed side asks
    // `path_query_events_reversed_value` and stores the records at `out`. Same RAM and result.
    // Branches: random list counts 0..4 (also negative), ranges random edge floats, max 0..3.
    fn new_query_rev_value(c: &mut Cpu) {
        let (path, out) = (arg64(c, 0) as u32, arg64(c, 1) as u32);
        let records =
            path_query_events_reversed_value(c, path, arg64(c, 2), farg(c, 0), farg(c, 1));
        for (n, rec) in records.iter().enumerate() {
            for (j, w) in rec.iter().enumerate() {
                c.bus
                    .write32(out.wrapping_add(16 * n as u32 + 4 * j as u32), *w);
            }
        }
        c.g[V0][0] = sx(records.len() as u32);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
        c.pc = c.g[RA][0] as u32;
    }

    fn drop_query_events(_: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == PATH_QUERY_EVENTS {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    #[test]
    fn path_query_events_reversed_value_boundary() {
        fakes::boundary_mapped(
            new_query_rev_value,
            120,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_a091, 0);
                c.pc = 0x0026_a090;
                fill(c, &mut r, PATH, 0x40 / 4);
                fill(c, &mut r, ENTRIES, 0x40 / 4);
                fill(c, &mut r, QUERY_OUT, 0x80 / 4);
                let base = ((seed % 7) as f32) * 2.0;
                c.bus.write32(PATH + PATH_BASE_TIME, base.to_bits());
                // The range list the path's `Path_QueryEvents` scans: `{count, items}` at `PATH`.
                c.bus
                    .write32(PATH + RANGE_COUNT, (seed % 6).wrapping_sub(1));
                c.bus.write32(PATH + RANGE_ENTRIES, ENTRIES);
                for i in 0..4u32 {
                    let item = ENTRIES + 16 * i;
                    let lo = ((seed + i) % 9) as f32 - 4.0;
                    c.bus.write32(item + RANGE_LO, lo.to_bits());
                    c.bus.write32(
                        item + RANGE_HI,
                        (lo + ((seed / 3 + i) % 4) as f32).to_bits(),
                    );
                }
                c.g[A0][0] = PATH as u64;
                c.g[A1][0] = QUERY_OUT as u64;
                c.g[A2][0] = [0u64, 1, 2, 12, 0xdead_beef_0000_0003][(seed / 6 % 5) as usize];
                c.g[A3][0] = 0;
                c.f[12] = ((seed % 5) as f32).to_bits();
                c.f[13] = ((seed % 3) as f32 - 1.0).to_bits();
            },
            drop_query_events,
            &[],
        );
    }

    // --- Path_HasEventInRangeReversed (0x26a0b8). ---------------------------------------------
    // Branches: a >= 0 (lo = base - a) vs a < 0 (lo = 0); b < 0 (Path_GetLength call, f0
    // result) vs b >= 0 (hi = base - b); f12/f13 set to lo/hi for Path_HasEventInRange; whole
    // path lane forwarded; whole callee v0 returned.

    pair!(new_has_rev, a_path_has_event_in_range_reversed);

    #[test]
    fn path_has_event_in_range_reversed_boundary() {
        fakes::boundary(new_has_rev, 80, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_a0b8, 0);
            c.pc = 0x0026_a0b8;
            arm(c);
            fill(c, &mut r, PATH, 0x40 / 4);
            c.bus.write32(PATH + PATH_BASE_TIME, r.edge_f32());
            c.bus.write32(LEN_CELL, r.edge_f32());
            c.bus.write64(RET_CELL, full64(&mut r));
            let vals = [
                1.0f32.to_bits(),
                (-1.0f32).to_bits(),
                0,
                0x8000_0000,
                0x0000_0001,
                0x7f7f_ffff,
            ];
            let a = vals[(seed % 6) as usize];
            let b = vals[((seed / 6) % 6) as usize];
            c.g[A0][0] = high_bits(&mut r) | PATH as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            c.f[12] = a;
            c.f[13] = b;
        });
    }

    // --- Path_ReadSegment (0x26a338). ----------------------------------------------------------
    // Straight-line: PathData_ReadVec3 with whole dst/src and a2=dst, then PathData_ReadFloat
    // with sx(dst+0xc)/sx(src+0xc) and the same whole a2; returns the second callee's whole v0.

    pair!(new_read_seg, a_path_read_segment);

    #[test]
    fn path_read_segment_boundary() {
        fakes::boundary(new_read_seg, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_a338, 0);
            c.pc = 0x0026_a338;
            arm(c);
            fill(c, &mut r, SRC, 0x20);
            fill(c, &mut r, DST, 0x20);
            c.bus.write64(RET_CELL, full64(&mut r));
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = if seed % 2 == 0 {
                high_bits(&mut r) | SRC as u64
            } else {
                full64(&mut r)
            };
            c.g[A2][0] = high_bits(&mut r) | DST as u64;
            c.g[A3][0] = 0;
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- Path_GetClosestPoint (0x26a428). ------------------------------------------------------
    // No calls: boundary_mapped over the real leaf. Branches: count <= 0 (-1, 0) vs 1..4;
    // flat flag 0, 1 and high-only nonzero; projection behind (t=0), inside (t=proj), beyond
    // len (t=len); flat xy and four-lane VU dot paths; improvement true and false; out aliasing
    // point on some seeds; whole f0/f1 result and out/dist RAM.

    pair_f0!(new_closest, a_path_get_closest_point);

    /// The `Path_GetClosestPoint` fixture; `alias`: `out` is the point on some seeds.
    fn closest_setup(c: &mut Cpu, seed: u32, alias: bool) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_a428, 0);
        c.pc = 0x0026_a428;
        fill(c, &mut r, PATH, 0x40 / 4);
        fill(c, &mut r, SEGS, 0x80 / 4);
        fill(c, &mut r, POINT, 0x10 / 4);
        fill(c, &mut r, OUT, 0x10 / 4);
        fill(c, &mut r, DIST, 0x08 / 4);
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_PATH_FAR), 1.0e37f32.to_bits());
        let count = [0i32, -1, 1, 2, 3, 4][(seed % 6) as usize];
        c.bus.write32(PATH + PATH_COUNT, count as u32);
        c.bus.write32(PATH + PATH_START_X, 0.0f32.to_bits());
        c.bus.write32(PATH + PATH_START_Y, 0.0f32.to_bits());
        c.bus.write32(PATH + PATH_START_Z, 0.0f32.to_bits());
        c.bus.write32(PATH + PATH_SEGMENTS, SEGS);
        for i in 0..6u32 {
            let seg = SEGS.wrapping_add(i * 16);
            c.bus.write32(seg, 1.0f32.to_bits());
            c.bus.write32(seg + 4, 0);
            c.bus.write32(seg + 8, 0);
            c.bus.write32(seg + 12, 1.0f32.to_bits());
        }
        let mode = (seed / 6) % 5;
        let px = match mode {
            0 => -1.0f32,
            1 => 0.5,
            2 => 2.5,
            3 => 10.0,
            _ => 2.5,
        };
        c.bus.write32(POINT, px.to_bits());
        c.bus.write32(POINT + 4, 1.0f32.to_bits());
        c.bus.write32(POINT + 8, 2.0f32.to_bits());
        c.bus.write32(POINT + 12, 3.0f32.to_bits());
        let out_ptr = if alias && seed % 7 == 0 { POINT } else { OUT };
        let flat = match seed % 3 {
            0 => 0u64,
            1 => 1,
            _ => 0x8000_0000_0000_0000,
        };
        c.g[A0][0] = high_bits(&mut r) | PATH as u64;
        c.g[A1][0] = high_bits(&mut r) | POINT as u64;
        c.g[A2][0] = high_bits(&mut r) | out_ptr as u64;
        c.g[A3][0] = high_bits(&mut r) | DIST as u64;
        c.g[T0][0] = flat;
        c.g[T1][0] = full64(&mut r);
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
    }

    #[test]
    fn path_get_closest_point_boundary() {
        fakes::boundary_mapped(
            new_closest,
            120,
            &|c, seed| closest_setup(c, seed, true),
            fakes::kernel_map,
            &[],
        );
    }

    // The owned core: the typed side reads the point, asks `path_get_closest_point_value` and
    // stores what the old body stored (`out` when a point was nearer, `*dist`, `f0`/`f1`). Same
    // fixture without the aliasing `out` (the core takes the point by value).
    fn new_closest_value(c: &mut Cpu) {
        let (path, point, out, dist) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
        let p = rdq(c, point).map(|w| f32::from_bits(w.0));
        let r = path_get_closest_point_value(c, path, p, arg64(c, 4) != 0);
        if let Some(q) = r.point {
            wrq(c, out, q.map(|x| VuF32(x.to_bits())));
        }
        wrf(c, dist, r.dist);
        c.f[0] = r.along.0;
        c.f[1] = r.dist.0;
        c.bus.write32(RESULT, c.f[0]);
        c.bus.write32(RESULT + 4, c.f[1]);
        c.pc = c.g[RA][0] as u32;
    }

    #[test]
    fn path_get_closest_point_value_boundary() {
        fakes::boundary_mapped(
            new_closest_value,
            120,
            &|c, seed| closest_setup(c, seed, false),
            fakes::kernel_map,
            &[],
        );
    }

    // --- Path_GetClosestPointFrom (0x26a638). --------------------------------------------------
    // No calls: boundary_mapped. Branches: cached (NodeID >= 0) vs uncached (negative,
    // including 0x8000_0000); count <= 0 vs 1..4; flat flag 0/1/high-only; projection behind,
    // inside (cached equality break), beyond len; limit < along window break; improvement true
    // and false; out aliasing cursor/point on some seeds; whole f0/f1 result and out/cursor/dist
    // RAM.

    pair_f0!(new_closest_from, a_path_get_closest_point_from);

    /// The `Path_GetClosestPointFrom` fixture; `alias`: `out` is the cursor or the point on some
    /// seeds.
    fn closest_from_setup(c: &mut Cpu, seed: u32, alias: bool) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_a638, 0);
        c.pc = 0x0026_a638;
        fill(c, &mut r, PATH, 0x40 / 4);
        fill(c, &mut r, SEGS, 0x80 / 4);
        fill(c, &mut r, POINT, 0x10 / 4);
        fill(c, &mut r, OUT, 0x10 / 4);
        fill(c, &mut r, DIST, 0x08 / 4);
        fill(c, &mut r, CURSOR, 0x20 / 4);
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_PATH_FAR_FROM), 1.0e37f32.to_bits());
        let windows = [0.5f32, 2.0, 3000.0, 0.0];
        c.bus.write32(
            GAME_GP.wrapping_sub(GP_PATH_WINDOW),
            windows[((seed / 7) % 4) as usize].to_bits(),
        );
        let count = [0i32, -1, 1, 2, 3, 4][((seed / 13) % 6) as usize];
        c.bus.write32(PATH + PATH_COUNT, count as u32);
        c.bus.write32(PATH + PATH_START_X, 0.0f32.to_bits());
        c.bus.write32(PATH + PATH_START_Y, 0.0f32.to_bits());
        c.bus.write32(PATH + PATH_START_Z, 0.0f32.to_bits());
        c.bus.write32(PATH + PATH_SEGMENTS, SEGS);
        for i in 0..6u32 {
            let seg = SEGS.wrapping_add(i * 16);
            c.bus.write32(seg, 1.0f32.to_bits());
            c.bus.write32(seg + 4, 0);
            c.bus.write32(seg + 8, 0);
            c.bus.write32(seg + 12, 1.0f32.to_bits());
        }
        let mode = (seed / 11) % 4;
        let px = match mode {
            0 => 0.5f32,
            1 => 2.5,
            2 => -1.0,
            _ => 10.0,
        };
        c.bus.write32(POINT, px.to_bits());
        c.bus.write32(POINT + 4, 1.0f32.to_bits());
        c.bus.write32(POINT + 8, 2.0f32.to_bits());
        c.bus.write32(POINT + 12, 3.0f32.to_bits());
        let cached = seed % 3 != 0;
        if cached {
            c.bus.write32(CURSOR, 0);
            c.bus.write32(CURSOR + 4, 0);
            c.bus.write32(CURSOR + 8, 0);
            c.bus.write32(CURSOR + 12, 1.0f32.to_bits());
            let params = [0.0f32, 0.5, 2.0, -1.0];
            c.bus.write32(
                CURSOR + CURSOR_PARAM,
                params[((seed / 5) % 4) as usize].to_bits(),
            );
            c.bus.write32(CURSOR + CURSOR_NODE, ((seed / 3) % 3) as u32);
        } else {
            let node = if seed % 11 == 0 {
                0x8000_0000u32
            } else {
                0xffff_ffff
            };
            c.bus.write32(CURSOR + CURSOR_PARAM, r.edge_f32());
            c.bus.write32(CURSOR + CURSOR_NODE, node);
        }
        let out_ptr = if alias && seed % 9 == 0 {
            CURSOR
        } else if alias && seed % 13 == 0 {
            POINT
        } else {
            OUT
        };
        let flat = match seed % 4 {
            0 => 0u64,
            1 => 1,
            2 => 0x8000_0000_0000_0000,
            _ => 0xdead_beef_0000_0000,
        };
        c.g[A0][0] = high_bits(&mut r) | PATH as u64;
        c.g[A1][0] = high_bits(&mut r) | POINT as u64;
        c.g[A2][0] = high_bits(&mut r) | out_ptr as u64;
        c.g[A3][0] = high_bits(&mut r) | DIST as u64;
        c.g[T0][0] = high_bits(&mut r) | CURSOR as u64;
        c.g[T1][0] = flat;
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
    }

    #[test]
    fn path_get_closest_point_from_boundary() {
        fakes::boundary_mapped(
            new_closest_from,
            120,
            &|c, seed| closest_from_setup(c, seed, true),
            fakes::kernel_map,
            &[],
        );
    }

    // The owned core, as for `Path_GetClosestPoint` (the core writes the cursor itself).
    fn new_closest_from_value(c: &mut Cpu) {
        let (path, point, out, dist) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
        let p = rdq(c, point).map(|w| f32::from_bits(w.0));
        let r = path_get_closest_point_from_value(c, path, p, arg(c, 4), arg64(c, 5) != 0);
        if let Some(q) = r.point {
            wrq(c, out, q.map(|x| VuF32(x.to_bits())));
        }
        wrf(c, dist, r.dist);
        c.f[0] = r.along.0;
        c.f[1] = r.dist.0;
        c.bus.write32(RESULT, c.f[0]);
        c.bus.write32(RESULT + 4, c.f[1]);
        c.pc = c.g[RA][0] as u32;
    }

    #[test]
    fn path_get_closest_point_from_value_boundary() {
        fakes::boundary_mapped(
            new_closest_from_value,
            120,
            &|c, seed| closest_from_setup(c, seed, false),
            fakes::kernel_map,
            &[],
        );
    }

    // --- Path_GetDirAtDistance (0x26a8b8). -----------------------------------------------------
    // No calls: boundary_mapped. Branches: t <= len selects early, repeated subtract advances
    // through 1..5 segments, t past the end selects the last segment; output dir xyz + w=0 and
    // whole-64 out return; high path bits ignored.

    pair!(new_dir, a_path_get_dir_at_distance);

    #[test]
    fn path_get_dir_at_distance_boundary() {
        fakes::boundary_mapped(
            new_dir,
            64,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_a8b8, 0);
                c.pc = 0x0026_a8b8;
                fill(c, &mut r, PATH, 0x40 / 4);
                fill(c, &mut r, SEGS, 0x100 / 4);
                fill(c, &mut r, OUT, 0x10 / 4);
                let count = [1u32, 2, 3, 4, 5][(seed % 5) as usize];
                c.bus.write32(PATH + PATH_COUNT, count);
                c.bus.write32(PATH + PATH_SEGMENTS, SEGS);
                for i in 0..5u32 {
                    let seg = SEGS.wrapping_add(i * 16);
                    c.bus.write32(seg, r.edge_f32());
                    c.bus.write32(seg + 4, r.edge_f32());
                    c.bus.write32(seg + 8, r.edge_f32());
                    c.bus.write32(seg + 12, 1.0f32.to_bits());
                }
                let ts = [
                    0.0f32.to_bits(),
                    0.5f32.to_bits(),
                    1.0f32.to_bits(),
                    1.5f32.to_bits(),
                    2.5f32.to_bits(),
                    10.0f32.to_bits(),
                    (-1.0f32).to_bits(),
                    0x0000_0001,
                ];
                c.g[A0][0] = high_bits(&mut r) | OUT as u64;
                c.g[A1][0] = high_bits(&mut r) | PATH as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = ts[(seed % 8) as usize];
                c.f[13] = r.next_u32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Path_BoundsDistance (0x26a9b0). -------------------------------------------------------
    // No calls: boundary_mapped. Branches: each axis point below min, above max or inside; the
    // largest-axis combine both branch orders (y < x vs not, and the z comparison); structured
    // seeds cover all 27 axis combinations, later seeds use PS2 edge floats.

    pair_f0!(new_bounds, a_path_bounds_distance);

    #[test]
    fn path_bounds_distance_boundary() {
        fakes::boundary_mapped(
            new_bounds,
            72,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_a9b0, 0);
                c.pc = 0x0026_a9b0;
                fill(c, &mut r, BOX, 0x40 / 4);
                fill(c, &mut r, PVEC, 0x10 / 4);
                if seed < 27 {
                    let mins = [0.0f32, 0.0, 0.0];
                    let maxs = [10.0f32, 10.0, 10.0];
                    for a in 0..3usize {
                        c.bus.write32(BOX + 0x1c + 4 * a as u32, mins[a].to_bits());
                        c.bus.write32(BOX + 0x28 + 4 * a as u32, maxs[a].to_bits());
                    }
                    let mag = [3.0f32, 2.0, 1.0];
                    for a in 0..3usize {
                        let m = (seed / [1u32, 3, 9][a]) % 3;
                        let v = match m {
                            0 => -mag[a],
                            1 => 10.0 + mag[a],
                            _ => 5.0,
                        };
                        c.bus.write32(PVEC + 4 * a as u32, v.to_bits());
                    }
                } else {
                    for i in 0..3u32 {
                        let lo = r.edge_f32();
                        let hi = r.edge_f32();
                        c.bus.write32(BOX + 0x1c + 4 * i, lo);
                        c.bus.write32(BOX + 0x28 + 4 * i, hi);
                        c.bus.write32(PVEC + 4 * i, r.edge_f32());
                    }
                }
                c.g[A0][0] = high_bits(&mut r) | BOX as u64;
                c.g[A1][0] = high_bits(&mut r) | PVEC as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.next_u32();
                c.f[13] = r.next_u32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Path_ReadEvent (0x26a378). ------------------------------------------------------------
    // Branches: the key is the table's first entry (index stays 0), another entry (index 1..20,
    // the scan loop), or absent (index 0 after the whole scan; positive and negative keys); the
    // source on a word and 1 or 2 bytes past one; high
    // lanes on the source and destination pointers. The old body's `PathData_ReadInt` into its
    // private stack key word is dropped by the map (the typed side reads the key in place); the
    // three field reads into `dst` are compared.

    fn read_event_map(_c: &mut Cpu, r: &[u64; 7]) -> Map {
        let stacky = (SP.wrapping_sub(0x4000)..SP).contains(&(r[1] as u32));
        if r[0] as u32 == 0x0026_ba68 && stacky {
            Map::Drop(0)
        } else {
            Map::Keep
        }
    }

    pair!(new_read_event, a_path_read_event);

    #[test]
    fn path_read_event_boundary() {
        fakes::boundary_mapped(
            new_read_event,
            75,
            &|c, seed| {
                let mut r = setup_clone(c, seed, 0x0026_a378);
                c.pc = 0x0026_a378;
                let src = SRC + seed / 25;
                fill(c, &mut r, SRC, 0x14 / 4);
                fill(c, &mut r, DST, 0x10 / 4);
                for i in 0..21u32 {
                    c.bus.write32(0x0044_53d0 + 4 * i, i * 3);
                }
                let key = match seed % 25 {
                    k @ 0..=20 => k * 3,
                    21 => 1,
                    22 => 0x8000_0001,
                    23 => 0xffff_ffff,
                    _ => 64,
                };
                for (i, b) in key.to_le_bytes().into_iter().enumerate() {
                    c.bus.write8(src + i as u32, b);
                }
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r) | src as u64;
                c.g[A2][0] = high_bits(&mut r) | DST as u64;
                c.g[A3][0] = full64(&mut r);
            },
            read_event_map,
            &[],
        );
    }
}
