//! `src/replay/replay.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-replay-replay-1`): the replay's snapshot list and stepping, the highlight slots, and
//! the world-state restore (`WorldState_Read` and the object, dead-object and process-list passes).
//!
//! State stays in guest RAM where the register-level code still reads it, through named offsets.
//! A snapshot list (`SnapshotList`) is `{ head, tail, count }`; its nodes (`Snapshot`) are doubly
//! linked at `+0x14` (next) and `+0x18` (previous), with the frame at `+0x30`. The replay keeps
//! its current snapshot index at `+0x484`, the current snapshot at `+0x488` and the two input
//! run lists at `+0x48c` and `+0x490`. A highlight slot is `{ index; data[0xac] @ +4; ...; rider
//! @ +0xb0 }`; a rider's per-slot highlight bits are the byte at `+0x1e`.
//!
//! The world-state functions read through the replay stream's virtual `read` (slot 2, vtable at
//! `+0x0`) into small buffers below `sp` for the duration of the calls. The object-type jump table
//! (`0x4816c0`, 23 entries) is a Rust table of `(size, tag, constructor)`: the old body read it
//! from `.rodata`; types 6 and 12 create nothing.
//!
//! Calls into code that is still register-level (the callees of other units, the same unit's
//! `Replay_FindSnapshot` and the typed functions of `frameptr`) are `gcall`s / `gvcall`s by
//! address, so the call logs match the old bodies'. Argument registers the old bodies pass on
//! unchanged to callees that take fewer arguments (stale `a1`..`a3`) are not reproduced, except
//! where the callee's arity is not known (`cWorldPainterMan_reset`).
//!
//! Floats: `Replay_HighlightSlotScore` scales the rider's time by 1000 through [`FpuF32`] (the
//! compare `5.0 <= x`, the product and the truncating `cvt.w.s`), in the old order.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames, the
//! FPU compare latch (`FCC`) and the scratch values the old bodies left in registers.

use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{Ai, GameModule};

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

/// `Replay_FindSnapshot(replay, frame)` (`cReplay_findFrame`): the snapshot for a frame.
const FIND_SNAPSHOT: u32 = 0x0026_e448;
const SNAPSHOT_LIST_REMOVE: u32 = 0x0026_e608;
/// `RunList_Seek(run_list, index)`.
const RUN_LIST_SEEK: u32 = 0x0026_d4d8;
const REPLAY_SNAP_TO_SNAPSHOT: u32 = 0x0026_e4b8;
const REPLAY_FIND_NEXT_SNAPSHOT: u32 = 0x0026_e468;
const REPLAY_FIND_PREV_SNAPSHOT: u32 = 0x0026_e490;
/// `Replay_SnapshotSetHighlightValue(rider, index, value)`.
const SET_HIGHLIGHT_VALUE: u32 = 0x0026_d730;
const WORLD_STATE_CREATE_OBJECT: u32 = 0x0026_ded8;
const WORLD_STATE_READ_OBJECTS: u32 = 0x0026_ddc0;
const WORLD_STATE_READ_DEAD_OBJECTS: u32 = 0x0026_e340;
const WORLD_STATE_NOTIFY_OBJECTS_RESTORED: u32 = 0x0026_de58;
/// `ReplayStream_PeekInt(stream)`: the node type of the next object.
const REPLAY_STREAM_PEEK_INT: u32 = 0x0026_ea68;
const REPLAY_STREAM_REWIND_READ: u32 = 0x0026_e9b0;
/// `cMemMan_alloc(size, tag, flags, 0)`.
const MEM_ALLOC: u32 = 0x0031_7d70;
/// `cDeadNode_cDeadNode(mem, model)`.
const DEAD_NODE_CTOR: u32 = 0x0035_06d8;
/// `cBucketMan_mergeBucket(manager, bucket)` and `purgeBucket`.
const BUCKET_MERGE: u32 = 0x0035_4c98;
const BUCKET_PURGE: u32 = 0x0035_5118;
/// `ProcessList_First(list)` / `ProcessList_Next(list, node, arg)`.
const PROCESS_LIST_FIRST: u32 = 0x0035_4ea8;
const PROCESS_LIST_NEXT: u32 = 0x0035_4ef8;
/// `cWorld_resetMap(world)`.
const WORLD_RESET_MAP: u32 = 0x003a_6800;
/// `AIsetseed(buffer)`.
const AI_SET_SEED: u32 = 0x0031_7908;
/// `cWorldPainterMan_reset` (called without loading `a0`).
const WORLD_PAINTER_RESET: u32 = 0x002c_03e8;
/// `cBE_getBE()` and `cBE_readFromReplayFrame(be, stream)`.
const BE_GET: u32 = 0x0014_dc80;
const BE_READ_REPLAY_FRAME: u32 = 0x0014_dfa8;
/// `cAvalanche::readFromReplayFrame(stream)`.
const AVALANCHE_READ_REPLAY_FRAME: u32 = 0x002d_9d68;
/// `cWScriptMan_readFromReplayFrame(self, stream)` and the crowd and particle managers'.
const WSCRIPT_READ_REPLAY_FRAME: u32 = 0x0030_bd20;
const CROWD2D_READ_REPLAY_FRAME: u32 = 0x0022_9e58;
const CROWD3D_READ_REPLAY_FRAME: u32 = 0x0034_4240;
const PARTICLES_READ_REPLAY_FRAME: u32 = 0x0035_7d28;
/// `cFocusMan_readFromReplayFrame(focus, stream)`.
const FOCUS_READ_REPLAY_FRAME: u32 = 0x0010_3578;
/// `cAI_updateOverlapList(ai)` and `cGameViewMan_updateAll(view)`.
const AI_UPDATE_OVERLAP_LIST: u32 = 0x0012_b788;
const GAME_VIEW_UPDATE_ALL: u32 = 0x0022_e840;

// --- Guest data. -------------------------------------------------------------------------------

/// `gp` of the game; its globals are addressed relative to it.
const GP: u32 = 0x004a_30f0;
/// `SSXApp` pointer (`gp - 0x848`): its `Game` at `+0x84`; the game's AI at `+0xc` and view
/// manager at `+0x84`; the AI's focus manager at `+0xa4`.
const SSX_APP: u32 = GP - 0x848;
const APP_GAME: u32 = 0x84;
#[cfg(all(test, feature = "ee-reference"))]
const GAME_AI: u32 = 0xc;
#[cfg(all(test, feature = "ee-reference"))]
const GAME_VIEWS: u32 = 0x84;
#[cfg(all(test, feature = "ee-reference"))]
const AI_FOCUS: u32 = 0xa4;
/// Where the AI's vtable pointer is, and the game's (at `+0x0`).
const AI_VTABLE: u32 = 0xcc;
/// The vtable slots (`{ i16 delta; i16; u32 fn }`): the stream's read (`+0x10`), the game's and
/// the AI's `readFromReplayFrame`, a process node's `apply` and a node's delete.
const VT_READ: u32 = 2;
const VT_GAME_READ_REPLAY_FRAME: u32 = 9;
const VT_AI_READ_REPLAY_FRAME: u32 = 8;
const VT_APPLY: u32 = 3;
const VT_DELETE: u32 = 1;
/// The process list (`gp + 0x2898`), the handle tables (`gp + 0x16c8`), the world-state globals
/// the restore reads and writes.
const PROCESS_LIST: u32 = GP + 0x2898;
const HANDLE_TABLES: u32 = GP + 0x16c8;
const WSCRIPT_MAN: u32 = GP + 0xce8;
const CROWD2D_MAN: u32 = GP - 0x6f0;
const CROWD3D_MAN: u32 = GP + 0xf00;
const PARTICLE_MAN: u32 = GP + 0xf38;
const OBJ_NODE_SORT_INDEX: u32 = GP + 0x2a88;
const OBJ_NODE_NO_SORT_INDEX: u32 = GP + 0x2a8c;
/// A process node's vtable pointer (`+0xc`).
const NODE_VTABLE: u32 = 0xc;

// A snapshot list and its nodes.
const L_HEAD: u32 = 0x0;
const L_TAIL: u32 = 0x4;
const L_COUNT: u32 = 0x8;
const S_NEXT: u32 = 0x14;
const S_PREV: u32 = 0x18;
const S_FRAME: u32 = 0x30;

// A `Replay`.
const R_SNAPSHOT_INDEX: u32 = 0x484;
const R_SNAPSHOT: u32 = 0x488;
const R_RUN_LISTS: u32 = 0x48c;

// A highlight slot and a rider.
const H_INDEX: u32 = 0x0;
const H_DATA: u32 = 0x4;
const H_RIDER: u32 = 0xb0;
const RIDER_HIGHLIGHT_BITS: u32 = 0x1e;
/// The slot fields `Replay_HighlightSlotScore` compares, and the candidate's.
const H_DISTANCE: u32 = 0xa0;
const H_TIME: u32 = 0xa8;
const D_DISTANCE: u32 = 0x9c;
const D_TIME: u32 = 0xa4;
const D_SPEED: u32 = 0x44;
/// The data block of a slot: 0xac bytes.
const DATA_CHUNKS: u32 = 5;
const DATA_BYTES: u32 = 0xac;

/// The vtable of `ReplayStream`.
const REPLAY_STREAM_VTABLE: u32 = 0x0048_1898;

/// `(size, tag, constructor)` of the node type `ty` (the old jump table at `0x4816c0`): the
/// object is allocated with `cMemMan_alloc(size, tag, 0x20000000, 0)` and built by
/// `constructor(mem, bucket, stream)`. Types 6 and 12 create nothing (`size == 0`).
const OBJECT_TYPES: [(u32, u32, u32); 23] = [
    (0x34, 0x004815f0, 0x00342d10),  // 0
    (0x6c, 0x00481600, 0x00341c80),  // 1
    (0x70, 0x00481610, 0x00359270),  // 2
    (0x88, 0x00481620, 0x00358db0),  // 3
    (0x80, 0x00481630, 0x003422e8),  // 4
    (0xb0, 0x00481640, 0x003464e0),  // 5
    (0, 0, 0),                       // 6: nothing
    (0x24, 0x004a3440, 0x003437c0),  // 7
    (0x50, 0x004a3448, 0x00341548),  // 8
    (0x10c, 0x004a3450, 0x0034cbe8), // 9
    (0x1c, 0x004a3458, 0x0034ae68),  // 10
    (0x6c0, 0x00481650, 0x00352168), // 11
    (0, 0, 0),                       // 12: nothing
    (0x2c, 0x00481660, 0x00357918),  // 13
    (0x7c, 0x00481670, 0x0034ed88),  // 14
    (0x48, 0x00481680, 0x003430d0),  // 15
    (0x1c, 0x004a3470, 0x00350f08),  // 16
    (0x2c, 0x004a3478, 0x00356e60),  // 17
    (0x218, 0x004a3460, 0x00358588), // 18
    (0x1c, 0x004a3468, 0x00350fd8),  // 19
    (0x80, 0x00481690, 0x00348fa0),  // 20
    (0x80, 0x004816a0, 0x00349db0),  // 21
    (0x3c, 0x004816b0, 0x00350b98),  // 22
];
const TYPE_DEAD_FADE: u32 = 22;
const OBJECT_FLAGS: u32 = 0x2000_0000;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (buffers a register-level callee
/// fills); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// `SSXApp->Game`.
fn game(c: &mut Cpu) -> u32 {
    let app = rd32(c, SSX_APP);
    rd32(c, app.wrapping_add(APP_GAME))
}

/// `SSXApp->Game->AI`.
fn game_ai(c: &mut Cpu) -> u32 {
    let g = game(c);
    c.read_object::<GameModule, _>(g, |g| g.ai)
}

/// The instance a handle (`id`: low byte the set, the rest the index) names, or 0: two table
/// levels (`tables -> +8 sets[id & 0xff] -> +0x1c refs[id >> 8]`), the reference's upper 24 bits
/// shifted to a pointer.
fn resolve_dead_ref(c: &mut Cpu, id: u32) -> u32 {
    let tables = rd32(c, HANDLE_TABLES);
    let tables = rd32(c, tables);
    let sets = rd32(c, tables.wrapping_add(8));
    let set = rd32(c, sets.wrapping_add((id & 0xff) << 2));
    if set == 0 {
        return 0;
    }
    let refs = rd32(c, set.wrapping_add(0x1c));
    let entry = rd32(c, refs.wrapping_add((id >> 8) << 2));
    if entry >> 8 != 0 {
        (entry >> 8) << 2
    } else {
        0
    }
}

// --- Snapshot list. ----------------------------------------------------------------------------

/// `SnapshotList* SnapshotList_ctor(list)` (0x26e5a8): empty the list. Returns `list`.
pub fn snapshot_list_ctor(c: &mut Cpu, list: u32) -> u32 {
    wr32(c, list + L_TAIL, 0);
    wr32(c, list + L_HEAD, 0);
    wr32(c, list + L_COUNT, 0);
    list
}

/// `void SnapshotList_Clear(list)` (0x26e5c0): empty the list.
pub fn snapshot_list_clear(c: &mut Cpu, list: u32) {
    wr32(c, list + L_COUNT, 0);
    wr32(c, list + L_TAIL, 0);
    wr32(c, list + L_HEAD, 0);
}

/// `int SnapshotList_Remove(list, node)` (0x26e608): unlink `node` from the doubly linked list
/// (the head and tail follow) and decrement the count. Returns the new count.
pub fn snapshot_list_remove(c: &mut Cpu, list: u32, node: u32) -> u32 {
    if node == rd32(c, list + L_HEAD) {
        let next = rd32(c, node + S_NEXT);
        wr32(c, list + L_HEAD, next);
    }
    if node == rd32(c, list + L_TAIL) {
        let prev = rd32(c, node + S_PREV);
        wr32(c, list + L_TAIL, prev);
    }
    let next = rd32(c, node + S_NEXT);
    if next != 0 {
        let prev = rd32(c, node + S_PREV);
        wr32(c, next + S_PREV, prev);
    }
    let prev = rd32(c, node + S_PREV);
    if prev != 0 {
        let next = rd32(c, node + S_NEXT);
        wr32(c, prev + S_NEXT, next);
    }
    wr32(c, node + S_PREV, 0);
    wr32(c, node + S_NEXT, 0);
    let count = rd32(c, list + L_COUNT).wrapping_sub(1);
    wr32(c, list + L_COUNT, count);
    count
}

/// `Snapshot* SnapshotList_PopFront(list)` (0x26e670): unlink and return the first node.
pub fn snapshot_list_pop_front(c: &mut Cpu, list: u32) -> R<u32> {
    let node = rd32(c, list + L_HEAD);
    gcall(c, SNAPSHOT_LIST_REMOVE, [list, node])?;
    Ok(node)
}

/// `Snapshot* SnapshotList_FindByFrame(list, frame)` (0x26e6a0): walk the next links from the
/// head; stop at the last node, at a node whose frame is `frame`, or at the first node with a
/// smaller frame whose successor has a greater one (signed compares). Returns that node.
pub fn snapshot_list_find_by_frame(c: &mut Cpu, list: u32, frame: u32) -> u32 {
    let frame = frame as i32;
    let mut node = rd32(c, list + L_HEAD);
    loop {
        let next = rd32(c, node + S_NEXT);
        if next == 0 {
            break;
        }
        let time = rd32(c, node + S_FRAME) as i32;
        if time == frame {
            break;
        }
        if time < frame {
            let next_time = rd32(c, next + S_FRAME) as i32;
            if frame < next_time {
                break;
            }
        }
        node = next;
    }
    node
}

// --- Replay snapshot stepping. -----------------------------------------------------------------

/// `Snapshot* Replay_FindNextSnapshot(replay, frame)` (0x26e468): the snapshot found for
/// `frame`, or its successor when it has one.
pub fn replay_find_next_snapshot(c: &mut Cpu, replay: u32, frame: u32) -> R<u32> {
    let found = gcall(c, FIND_SNAPSHOT, [replay, frame])?;
    let next = rd32(c, found.wrapping_add(S_NEXT));
    Ok(if next != 0 { next } else { found })
}

/// `Snapshot* Replay_FindPrevSnapshot(replay, frame)` (0x26e490): the snapshot found for
/// `frame`, or its predecessor when it has one.
pub fn replay_find_prev_snapshot(c: &mut Cpu, replay: u32, frame: u32) -> R<u32> {
    let found = gcall(c, FIND_SNAPSHOT, [replay, frame])?;
    let prev = rd32(c, found.wrapping_add(S_PREV));
    Ok(if prev != 0 { prev } else { found })
}

/// `void Replay_SnapToSnapshot(replay)` (0x26e4b8): find the snapshot for the current index,
/// keep it as the current one, step the index to its frame and seek both input run lists there.
pub fn replay_snap_to_snapshot(c: &mut Cpu, replay: u32) -> R<()> {
    let index = rd32(c, replay + R_SNAPSHOT_INDEX);
    let snapshot = gcall(c, FIND_SNAPSHOT, [replay, index])?;
    wr32(c, replay + R_SNAPSHOT, snapshot);
    let frame = rd32(c, snapshot.wrapping_add(S_FRAME));
    wr32(c, replay + R_SNAPSHOT_INDEX, frame);
    // The second run list is read after the first one's seek, as the old body did.
    let mut run_list = rd32(c, replay + R_RUN_LISTS);
    for i in 0..2 {
        if run_list != 0 {
            let index = rd32(c, replay + R_SNAPSHOT_INDEX);
            gcall(c, RUN_LIST_SEEK, [run_list, index])?;
        }
        if i == 0 {
            run_list = rd32(c, replay + R_RUN_LISTS + 4);
        }
    }
    Ok(())
}

/// `void Replay_SeekNextSnapshot(replay)` (0x26e528): find the snapshot after the current index,
/// keep it as the current one, step the index to its frame and snap the replay there.
pub fn replay_seek_next_snapshot(c: &mut Cpu, replay: u32) -> R<()> {
    let index = rd32(c, replay + R_SNAPSHOT_INDEX);
    let snapshot = gcall(c, REPLAY_FIND_NEXT_SNAPSHOT, [replay, index])?;
    wr32(c, replay + R_SNAPSHOT, snapshot);
    let frame = rd32(c, snapshot.wrapping_add(S_FRAME));
    wr32(c, replay + R_SNAPSHOT_INDEX, frame);
    gcall(c, REPLAY_SNAP_TO_SNAPSHOT, [replay])?;
    Ok(())
}

/// `void Replay_SeekPrevSnapshot(replay)` (0x26e568): the same one snapshot backwards.
pub fn replay_seek_prev_snapshot(c: &mut Cpu, replay: u32) -> R<()> {
    let index = rd32(c, replay + R_SNAPSHOT_INDEX);
    let snapshot = gcall(c, REPLAY_FIND_PREV_SNAPSHOT, [replay, index])?;
    wr32(c, replay + R_SNAPSHOT, snapshot);
    let frame = rd32(c, snapshot.wrapping_add(S_FRAME));
    wr32(c, replay + R_SNAPSHOT_INDEX, frame);
    gcall(c, REPLAY_SNAP_TO_SNAPSHOT, [replay])?;
    Ok(())
}

// --- Replay highlight. -------------------------------------------------------------------------

/// `void Replay_HighlightSlotClear(slot)` (0x26e800): clear the slot's highlight bit in its
/// rider's flag byte and drop the rider.
pub fn replay_highlight_slot_clear(c: &mut Cpu, slot: u32) {
    let rider = rd32(c, slot + H_RIDER);
    if rider != 0 {
        let index = rd32(c, slot + H_INDEX);
        let bits = c.lbu(rider + RIDER_HIGHLIGHT_BITS) as u32;
        c.sb(
            rider + RIDER_HIGHLIGHT_BITS,
            (bits & !(1u32 << (index & 31))) as u64,
        );
        wr32(c, slot + H_RIDER, 0);
    }
}

/// `void Replay_HighlightSlotDetach(slot)` (0x26e7f8): forget the slot's rider.
pub fn replay_highlight_slot_detach(c: &mut Cpu, slot: u32) {
    wr32(c, slot + H_RIDER, 0);
}

/// `void Replay_HighlightSlotBegin(slot, rider, src)` (0x26e6e0): set the rider's highlight bit
/// for the slot, tell the snapshot system, attach the rider and copy the 0xac-byte data block
/// from `src` (0x20 bytes at a time, the last 12 bytes separately).
pub fn replay_highlight_slot_begin(c: &mut Cpu, slot: u32, rider: u32, src: u32) -> R<()> {
    let index = rd32(c, slot + H_INDEX);
    let bits = c.lbu(rider + RIDER_HIGHLIGHT_BITS) as u32;
    c.sb(
        rider + RIDER_HIGHLIGHT_BITS,
        (bits | (1u32 << (index & 31))) as u64,
    );
    let index = rd32(c, slot + H_INDEX);
    gcall(c, SET_HIGHLIGHT_VALUE, [rider, index, 0])?;
    wr32(c, slot + H_RIDER, rider);
    let dst = slot + H_DATA;
    // `src` is the rider metrix's totals record: read the block out of the typed object.
    c.peek_span(src, DATA_BYTES, |c| {
        for k in 0..DATA_CHUNKS {
            let (s, d) = (src.wrapping_add(0x20 * k), dst.wrapping_add(0x20 * k));
            let mut words = [0u32; 8];
            for (i, w) in words.iter_mut().enumerate() {
                *w = rd32(c, s.wrapping_add(4 * i as u32));
            }
            for (i, w) in words.iter().enumerate() {
                wr32(c, d.wrapping_add(4 * i as u32), *w);
            }
        }
        let (s, d) = (
            src.wrapping_add(0x20 * DATA_CHUNKS),
            dst.wrapping_add(0x20 * DATA_CHUNKS),
        );
        let tail = [
            rd32(c, s),
            rd32(c, s.wrapping_add(4)),
            rd32(c, s.wrapping_add(8)),
        ];
        for (i, w) in tail.iter().enumerate() {
            wr32(c, d.wrapping_add(4 * i as u32), *w);
        }
    });
    Ok(())
}

/// A word of the candidate's data block (the rider metrix's totals record, read through the
/// pointer the caller gave).
fn data_word(c: &mut Cpu, data: u32, field: u32) -> u32 {
    c.peek_span(data, DATA_BYTES, |c| rd32(c, data + field))
}

/// `int Replay_HighlightSlotScore(slot, data, mode)` (0x26e838): compare a candidate's distance
/// (mode non-zero; times 1000 when it is a speed of at least 5.0 and the difference is under
/// 1000) or time against the slot's; when it differs, hand the difference to the snapshot system
/// and return 1, else 0.
pub fn replay_highlight_slot_score(c: &mut Cpu, slot: u32, data: u32, mode: u32) -> R<u32> {
    let value;
    'time: {
        if mode != 0 {
            let diff = data_word(c, data, D_DISTANCE).wrapping_sub(rd32(c, slot + H_DISTANCE));
            if diff == 0 {
                return Ok(0);
            }
            if (diff as i32) < 1000 {
                let speed = FpuF32(data_word(c, data, D_SPEED));
                if !FpuF32(0x40a0_0000).le(speed) {
                    break 'time;
                }
                value = (speed * FpuF32(0x447a_0000)).to_i32() as u32;
            } else {
                value = diff;
            }
        } else {
            break 'time;
        }
        let (rider, index) = (rd32(c, slot + H_RIDER), rd32(c, slot + H_INDEX));
        gcall(c, SET_HIGHLIGHT_VALUE, [rider, index, value])?;
        return Ok(1);
    }
    let diff = data_word(c, data, D_TIME).wrapping_sub(rd32(c, slot + H_TIME));
    if diff == 0 {
        return Ok(0);
    }
    let (rider, index) = (rd32(c, slot + H_RIDER), rd32(c, slot + H_INDEX));
    gcall(
        c,
        SET_HIGHLIGHT_VALUE,
        [rider, index, 0u32.wrapping_sub(diff)],
    )?;
    Ok(1)
}

/// `ReplayStream* ReplayStream_ctor(stream)` (0x26e8e0): the stream vtable and an empty buffer.
/// Returns `stream`.
pub fn replay_stream_ctor(c: &mut Cpu, stream: u32) -> u32 {
    wr32(c, stream + 0x4, 0);
    wr32(c, stream, REPLAY_STREAM_VTABLE);
    wr32(c, stream + 0x8, 0);
    wr32(c, stream + 0xc, 0);
    wr32(c, stream + 0x10, 0);
    stream
}

// --- World state. ------------------------------------------------------------------------------

/// `void WorldState_NotifyObjectsRestored(this, arg)` (0x26de58): call the virtual `apply` of
/// every process of the process list.
pub fn world_state_notify_objects_restored(c: &mut Cpu, _this: u32, arg: u32) -> R<()> {
    let mut node = gcall(c, PROCESS_LIST_FIRST, [PROCESS_LIST, arg])?;
    while node != 0 {
        gvcall(c, node, NODE_VTABLE, VT_APPLY, &NO_ARGS)?;
        node = gcall(c, PROCESS_LIST_NEXT, [PROCESS_LIST, node, arg])?;
    }
    Ok(())
}

/// `void WorldState_ReadObjects(this, bucket, stream)` (0x26ddc0): read the object count
/// (`{ int count; int pad; }`), create that many objects, then merge the bucket.
pub fn world_state_read_objects(c: &mut Cpu, this: u32, bucket: u32, stream: u32) -> R<()> {
    framed(c, 0x60, |c, header| {
        gvcall(c, stream, 0, VT_READ, &[header, 8])?;
        if (rd32(c, header) as i32) > 0 {
            let mut created: i32 = 0;
            loop {
                created = created.wrapping_add(1);
                gcall(c, WORLD_STATE_CREATE_OBJECT, [this, bucket, stream])?;
                if created >= rd32(c, header) as i32 {
                    break;
                }
            }
        }
        gcall(c, BUCKET_MERGE, [PROCESS_LIST, bucket])?;
        Ok(())
    })
}

/// `void WorldState_ReadObject(this, bucket, stream)` (`WorldState_CreateObject`, 0x26ded8):
/// create the recorded object of the stream's next node type in a bucket (allocate, construct
/// with the stream). Types without a constructor (and out-of-range ones) read nothing; a
/// `DeadFade` node is deleted again at once, through its virtual destructor.
pub fn world_state_create_object(c: &mut Cpu, _this: u32, bucket: u32, stream: u32) -> R<()> {
    let ty = gcall(c, REPLAY_STREAM_PEEK_INT, [stream])?;
    let Some(&(size, tag, ctor)) = OBJECT_TYPES.get(ty as usize) else {
        return Ok(());
    };
    if size == 0 {
        return Ok(());
    }
    let mem = gcall(c, MEM_ALLOC, [size, tag, OBJECT_FLAGS, 0])?;
    let object = gcall(c, ctor, [mem, bucket, stream])?;
    if ty == TYPE_DEAD_FADE && object != 0 {
        // `delete object` (flag 3; the old body also left the object in `a2`).
        gvcall(c, object, NODE_VTABLE, VT_DELETE, &[3, object])?;
    }
    Ok(())
}

/// `void WorldState_ReadDeadObjects(this, stream)` (0x26e340): read the count
/// (`{ int count; int pad; }`), then for each a 4-byte handle; resolve it to its instance and
/// build a 0x1c-byte `DeadNode` on it.
pub fn world_state_read_dead_objects(c: &mut Cpu, _this: u32, stream: u32) -> R<()> {
    framed(c, 0x60, |c, header| {
        let handle = header + 0x10;
        wr32(c, handle, 0xffff_ffff);
        gvcall(c, stream, 0, VT_READ, &[header, 8])?;
        if (rd32(c, header) as i32) > 0 {
            let mut read: i32 = 0;
            loop {
                gvcall(c, stream, 0, VT_READ, &[handle, 4])?;
                let mem = gcall(c, MEM_ALLOC, [0x1c, DEAD_OBJECT_TAG, OBJECT_FLAGS, 0])?;
                let id = rd32(c, handle);
                let model = resolve_dead_ref(c, id);
                // (`a2` and `a3` are the memory and zero, as the old body left them.)
                gcall(c, DEAD_NODE_CTOR, [mem, model, mem, 0])?;
                read = read.wrapping_add(1);
                if read >= rd32(c, header) as i32 {
                    break;
                }
            }
        }
        Ok(())
    })
}

/// The allocation tag of a dead node (`str_Dead_Object`).
const DEAD_OBJECT_TAG: u32 = 0x0048_1720;

/// `void WorldState_Read(this, stream)` (0x26dbf0, `cReplay::restoreFrame`): restore the whole
/// game state from a replay frame: clear the dynamic buckets, reset the map, rewind the stream
/// and read each system's part in recording order (the AI seed, the two object-sort indices, the
/// BE, game, AI, avalanche, scripts, crowds, particles, the objects and dead objects, the
/// focus manager), then notify the objects, rebuild the AI overlap list and update the views.
pub fn world_state_read(c: &mut Cpu, this: u32, stream: u32) -> R<()> {
    gcall(c, BUCKET_MERGE, [PROCESS_LIST, 1])?;
    gcall(c, BUCKET_PURGE, [PROCESS_LIST, 1])?;
    gcall(c, BUCKET_PURGE, [PROCESS_LIST, 8])?;
    let world = rd32(c, HANDLE_TABLES);
    gcall(c, WORLD_RESET_MAP, [world])?;
    gcall(c, REPLAY_STREAM_REWIND_READ, [stream])?;
    framed(c, 0x70, |c, seed| {
        gvcall(c, stream, 0, VT_READ, &[seed, 0x18])?;
        gcall(c, AI_SET_SEED, [seed])?;
        let saved = seed + 0x20;
        gvcall(c, stream, 0, VT_READ, &[saved, 4])?;
        let value = rd32(c, saved);
        wr32(c, OBJ_NODE_SORT_INDEX, value);
        // The second read's registers reach the painter reset (it is called without loading
        // `a0`): `this` of the read, the buffer, 4 and the stream's vtable.
        let vtable = rd32(c, stream);
        let delta = c.lh(vtable.wrapping_add(0x10)) as u32;
        gvcall(c, stream, 0, VT_READ, &[saved, 4])?;
        let value = rd32(c, saved);
        wr32(c, OBJ_NODE_NO_SORT_INDEX, value);
        gcall(
            c,
            WORLD_PAINTER_RESET,
            [stream.wrapping_add(delta), saved, 4, vtable],
        )?;
        Ok(())
    })?;
    let be = gcall(c, BE_GET, NO_ARGS)?;
    gcall(c, BE_READ_REPLAY_FRAME, [be, stream])?;
    let g = game(c);
    c.release_object(g);
    gvcall(c, g, 0, VT_GAME_READ_REPLAY_FRAME, &[stream])?;
    let ai = game_ai(c);
    c.release_object(ai);
    gvcall(c, ai, AI_VTABLE, VT_AI_READ_REPLAY_FRAME, &[stream])?;
    gcall(c, AVALANCHE_READ_REPLAY_FRAME, [stream])?;
    for (read, global) in [
        (WSCRIPT_READ_REPLAY_FRAME, WSCRIPT_MAN),
        (CROWD2D_READ_REPLAY_FRAME, CROWD2D_MAN),
        (CROWD3D_READ_REPLAY_FRAME, CROWD3D_MAN),
        (PARTICLES_READ_REPLAY_FRAME, PARTICLE_MAN),
    ] {
        let manager = rd32(c, global);
        gcall(c, read, [manager, stream])?;
    }
    gcall(c, WORLD_STATE_READ_OBJECTS, [this, 1, stream])?;
    gcall(c, WORLD_STATE_READ_DEAD_OBJECTS, [this, stream])?;
    let focus = {
        let ai = game_ai(c);
        c.read_object::<Ai, _>(ai, |a| a.focus_man)
    };
    gcall(c, FOCUS_READ_REPLAY_FRAME, [focus, stream])?;
    gcall(c, WORLD_STATE_NOTIFY_OBJECTS_RESTORED, [this, 1])?;
    let ai = game_ai(c);
    c.release_object(ai);
    gcall(c, AI_UPDATE_OVERLAP_LIST, [ai])?;
    let views = {
        let g = game(c);
        c.read_object::<GameModule, _>(g, |g| g.view_man)
    };
    gcall(c, GAME_VIEW_UPDATE_ALL, [views])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

macro_rules! adapter {
    ($name:ident, |$c:ident| $call:expr) => {
        fn $name($c: &mut Cpu) {
            let ra = $c.g[RA][0];
            let r: R<u32> = $call;
            done($c, ra, r);
        }
    };
}

/// A function without calls: its result goes to `v0`, then it returns.
macro_rules! leaf {
    ($name:ident, |$c:ident| $call:expr) => {
        fn $name($c: &mut Cpu) {
            let v: u32 = $call;
            set_ret($c, v);
            ret($c);
        }
    };
}

leaf!(a_snapshot_list_ctor, |c| {
    let a = arg(c, 0);
    snapshot_list_ctor(c, a)
});
leaf!(a_snapshot_list_clear, |c| {
    let a = arg(c, 0);
    snapshot_list_clear(c, a);
    0
});
leaf!(a_snapshot_list_remove, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    snapshot_list_remove(c, a, b)
});
leaf!(a_snapshot_list_find_by_frame, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    snapshot_list_find_by_frame(c, a, b)
});
leaf!(a_highlight_slot_clear, |c| {
    let a = arg(c, 0);
    replay_highlight_slot_clear(c, a);
    0
});
leaf!(a_highlight_slot_detach, |c| {
    let a = arg(c, 0);
    replay_highlight_slot_detach(c, a);
    0
});
leaf!(a_replay_stream_ctor, |c| {
    let a = arg(c, 0);
    replay_stream_ctor(c, a)
});

adapter!(a_snapshot_list_pop_front, |c| {
    let a = arg(c, 0);
    snapshot_list_pop_front(c, a)
});
adapter!(a_find_next_snapshot, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_find_next_snapshot(c, a, b)
});
adapter!(a_find_prev_snapshot, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    replay_find_prev_snapshot(c, a, b)
});
adapter!(a_snap_to_snapshot, |c| {
    let a = arg(c, 0);
    replay_snap_to_snapshot(c, a).map(|_| 0)
});
adapter!(a_seek_next_snapshot, |c| {
    let a = arg(c, 0);
    replay_seek_next_snapshot(c, a).map(|_| 0)
});
adapter!(a_seek_prev_snapshot, |c| {
    let a = arg(c, 0);
    replay_seek_prev_snapshot(c, a).map(|_| 0)
});
adapter!(a_highlight_slot_begin, |c| {
    let (a, b, d) = (arg(c, 0), arg(c, 1), arg(c, 2));
    replay_highlight_slot_begin(c, a, b, d).map(|_| 0)
});
adapter!(a_highlight_slot_score, |c| {
    let (a, b, d) = (arg(c, 0), arg(c, 1), arg(c, 2));
    replay_highlight_slot_score(c, a, b, d)
});
adapter!(a_notify_objects_restored, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    world_state_notify_objects_restored(c, a, b).map(|_| 0)
});
adapter!(a_read_objects, |c| {
    let (a, b, d) = (arg(c, 0), arg(c, 1), arg(c, 2));
    world_state_read_objects(c, a, b, d).map(|_| 0)
});
adapter!(a_create_object, |c| {
    let (a, b, d) = (arg(c, 0), arg(c, 1), arg(c, 2));
    world_state_create_object(c, a, b, d).map(|_| 0)
});
adapter!(a_read_dead_objects, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    world_state_read_dead_objects(c, a, b).map(|_| 0)
});
adapter!(a_world_state_read, |c| {
    let (a, b) = (arg(c, 0), arg(c, 1));
    world_state_read(c, a, b).map(|_| 0)
});

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0026_ddc0, a_read_objects, "WorldState_ReadObjects"),
    (
        0x0026_de58,
        a_notify_objects_restored,
        "WorldState_NotifyObjectsRestored",
    ),
    (0x0026_e468, a_find_next_snapshot, "Replay_FindNextSnapshot"),
    (0x0026_e490, a_find_prev_snapshot, "Replay_FindPrevSnapshot"),
    (0x0026_e4b8, a_snap_to_snapshot, "Replay_SnapToSnapshot"),
    (0x0026_e528, a_seek_next_snapshot, "Replay_SeekNextSnapshot"),
    (0x0026_e568, a_seek_prev_snapshot, "Replay_SeekPrevSnapshot"),
    (0x0026_e5a8, a_snapshot_list_ctor, "SnapshotList_ctor"),
    (0x0026_e5c0, a_snapshot_list_clear, "SnapshotList_Clear"),
    (0x0026_e608, a_snapshot_list_remove, "SnapshotList_Remove"),
    (
        0x0026_e670,
        a_snapshot_list_pop_front,
        "SnapshotList_PopFront",
    ),
    (
        0x0026_e800,
        a_highlight_slot_clear,
        "Replay_HighlightSlotClear",
    ),
    (
        0x0026_e838,
        a_highlight_slot_score,
        "Replay_HighlightSlotScore",
    ),
    (0x0026_e8e0, a_replay_stream_ctor, "ReplayStream_ctor"),
    (
        0x0026_e6e0,
        a_highlight_slot_begin,
        "Replay_HighlightSlotBegin",
    ),
    (
        0x0026_e7f8,
        a_highlight_slot_detach,
        "Replay_HighlightSlotDetach",
    ),
    (0x0026_ded8, a_create_object, "WorldState_CreateObject"),
    (
        0x0026_e340,
        a_read_dead_objects,
        "WorldState_ReadDeadObjects",
    ),
    (
        0x0026_e6a0,
        a_snapshot_list_find_by_frame,
        "SnapshotList_FindByFrame",
    ),
    (0x0026_dbf0, a_world_state_read, "WorldState_Read"),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, Rng, elf_image};
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    const SEEDS: u32 = 200;
    /// The gate of the fake callees, their call counter, the scripted answers (the node type
    /// `PeekInt` answers, the snapshot the finders answer, the object the dead-fade constructor
    /// answers, the head of the process list), the stream reads' call counter and script (the
    /// word the n-th read writes into its buffer), and where the wrappers store `v0`.
    const GATE: u32 = DATA + 0x7800;
    const MAGIC: u32 = 0x5d00_6a61;
    const COUNTER: u32 = DATA + 0x7804;
    const A_TYPE: u32 = DATA + 0x7808;
    const A_FOUND: u32 = DATA + 0x780c;
    const A_DEAD_FADE: u32 = DATA + 0x7810;
    const NODE_HEAD: u32 = DATA + 0x7814;
    const RD_N: u32 = DATA + 0x7818;
    const RES: u32 = DATA + 0x781c;
    const RD_SCRIPT: u32 = DATA + 0x7820;
    /// The stream's virtual read target: a fake that writes the scripted word into the buffer
    /// in `a1`.
    const READER: u32 = 0x0000_4900;
    const DEAD_FADE_CTOR: u32 = 0x0035_0b98;

    const SELF: u32 = DATA + 0x1000;
    const LIST: u32 = DATA + 0x1800;
    const SNAPS: u32 = DATA + 0x2000;
    const OTHER: u32 = DATA + 0x2400;
    const RIDER: u32 = DATA + 0x2800;
    const SRC: u32 = DATA + 0x2c00;
    const STREAM: u32 = DATA + 0x3000;
    const STREAM_VT: u32 = DATA + 0x3100;
    const NODE_VT: u32 = DATA + 0x3200;
    const NODES: u32 = DATA + 0x3400;
    const APP: u32 = DATA + 0x3800;
    const GAME: u32 = DATA + 0x3900;
    const GAME_VT: u32 = DATA + 0x3a00;
    const AI: u32 = DATA + 0x3b00;
    const AI_VT: u32 = DATA + 0x3c00;
    const DF_OBJ: u32 = DATA + 0x3d00;
    const DF_VT: u32 = DATA + 0x3e00;
    const TABLES: u32 = DATA + 0x4000;
    const LEVEL1: u32 = DATA + 0x4100;
    const SETS: u32 = DATA + 0x4200;
    const SET: u32 = DATA + 0x4300;
    const REFS: u32 = DATA + 0x4400;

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

    /// All eight argument registers (the unlisted ones zero, so stale arguments are fixed).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    /// A vtable slot `{ delta; fn }` at `vt + off`, the delta random.
    fn slot(c: &mut Cpu, r: &mut Rng, vt: u32, off: u32, f: u32) {
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(vt + off, delta as u16);
        put32(c, vt + off + 4, f);
    }

    /// The scripted words the stream reads write.
    fn script(c: &mut Cpu, words: &[u32]) {
        for (i, w) in words.iter().enumerate() {
            put32(c, RD_SCRIPT + 4 * i as u32, *w);
        }
    }

    /// The stream: vtable with the read at slot 2.
    fn stream(c: &mut Cpu, r: &mut Rng) {
        put32(c, STREAM, STREAM_VT);
        slot(c, r, STREAM_VT, 0x10, READER);
    }

    fn miss(c: &mut Cpu, target: u32) {
        if target == READER {
            let n = c.bus.read32(RD_N);
            c.bus.write32(RD_N, n + 1);
            let word = c.bus.read32(RD_SCRIPT + 4 * (n & 7));
            let buf = c.g[A1][0] as u32;
            c.bus.write32(buf, word);
        }
        fakes::fake_call(c, target);
    }

    /// Stale argument registers the old bodies pass on to callees that take fewer arguments are
    /// not reproduced: a call to a target of `arity` is compared with its unused registers
    /// zero.
    fn lax(c: &mut Cpu, r: &[u64; 7], arity: &[(u32, usize)]) -> Map {
        match arity.iter().find(|(t, _)| *t as u64 == r[0]) {
            Some(&(_, n)) => {
                let mut x = *r;
                for a in &mut x[1 + n..5] {
                    *a = 0;
                }
                Map::As(x)
            }
            None => fakes::kernel_map(c, r),
        }
    }

    fn map_snap(c: &mut Cpu, r: &[u64; 7]) -> Map {
        lax(c, r, &[(REPLAY_SNAP_TO_SNAPSHOT, 1)])
    }
    fn map_notify(c: &mut Cpu, r: &[u64; 7]) -> Map {
        lax(c, r, &[(fakes::FAKE, 1)])
    }
    fn map_read_objects(c: &mut Cpu, r: &[u64; 7]) -> Map {
        lax(c, r, &[(READER, 3), (BUCKET_MERGE, 2)])
    }
    fn map_read_dead(c: &mut Cpu, r: &[u64; 7]) -> Map {
        lax(c, r, &[(READER, 3)])
    }
    fn map_create(c: &mut Cpu, r: &[u64; 7]) -> Map {
        lax(c, r, &[(REPLAY_STREAM_PEEK_INT, 1)])
    }
    fn map_read(c: &mut Cpu, r: &[u64; 7]) -> Map {
        lax(
            c,
            r,
            &[
                (WORLD_RESET_MAP, 1),
                (REPLAY_STREAM_REWIND_READ, 1),
                (AI_SET_SEED, 1),
                (BE_GET, 0),
                (BE_READ_REPLAY_FRAME, 2),
                (fakes::FAKE, 2),
                (READER, 3),
                (AVALANCHE_READ_REPLAY_FRAME, 1),
                (WSCRIPT_READ_REPLAY_FRAME, 2),
                (CROWD2D_READ_REPLAY_FRAME, 2),
                (CROWD3D_READ_REPLAY_FRAME, 2),
                (PARTICLES_READ_REPLAY_FRAME, 2),
                (WORLD_STATE_READ_OBJECTS, 3),
                (WORLD_STATE_READ_DEAD_OBJECTS, 2),
                (FOCUS_READ_REPLAY_FRAME, 2),
                (WORLD_STATE_NOTIFY_OBJECTS_RESTORED, 2),
                (AI_UPDATE_OVERLAP_LIST, 1),
                (GAME_VIEW_UPDATE_ALL, 1),
            ],
        )
    }

    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        map: fakes::MapFn,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x6a00_0000 ^ entry as u64, 0);
                c.hooks.miss = miss;
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`). ----------------------------------------------------------

    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64);
        let v0 = match addr {
            REPLAY_STREAM_PEEK_INT => c.bus.read32(A_TYPE),
            FIND_SNAPSHOT | REPLAY_FIND_NEXT_SNAPSHOT | REPLAY_FIND_PREV_SNAPSHOT => {
                c.bus.read32(A_FOUND)
            }
            PROCESS_LIST_FIRST => c.bus.read32(NODE_HEAD),
            PROCESS_LIST_NEXT => {
                let node = c.g[A1][0] as u32;
                c.bus.read32(node + 0x40)
            }
            DEAD_FADE_CTOR => c.bus.read32(A_DEAD_FADE),
            _ => 0x0080_0000 + (h as u32 & 0x3fff0),
        };
        c.g[V0][0] = sx(v0);
        c.f[0] = h as u32;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gate_fakes {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, &$prev, $generated);
                    }
                    fake_answer(c, $addr);
                }
            )*
            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $( hook(addr_of_mut!($slot), $fake, &$prev); )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gate_fakes! {
        (fk_0026e448, PV_0026E448, 0x0026e448, ssx3_ee::s07::OVERRIDE_0026E448, ssx3_ee::s07::f_0026e448__generated),
        (fk_0026e608, PV_0026E608, 0x0026e608, ssx3_ee::s07::OVERRIDE_0026E608, ssx3_ee::s07::f_0026e608__generated),
        (fk_0026d4d8, PV_0026D4D8, 0x0026d4d8, ssx3_ee::s07::OVERRIDE_0026D4D8, ssx3_ee::s07::f_0026d4d8__generated),
        (fk_0026e4b8, PV_0026E4B8, 0x0026e4b8, ssx3_ee::s07::OVERRIDE_0026E4B8, ssx3_ee::s07::f_0026e4b8__generated),
        (fk_0026e468, PV_0026E468, 0x0026e468, ssx3_ee::s07::OVERRIDE_0026E468, ssx3_ee::s07::f_0026e468__generated),
        (fk_0026e490, PV_0026E490, 0x0026e490, ssx3_ee::s07::OVERRIDE_0026E490, ssx3_ee::s07::f_0026e490__generated),
        (fk_0026d730, PV_0026D730, 0x0026d730, ssx3_ee::s07::OVERRIDE_0026D730, ssx3_ee::s07::f_0026d730__generated),
        (fk_00354c98, PV_00354C98, 0x00354c98, ssx3_ee::s11::OVERRIDE_00354C98, ssx3_ee::s11::f_00354c98__generated),
        (fk_00354ea8, PV_00354EA8, 0x00354ea8, ssx3_ee::s11::OVERRIDE_00354EA8, ssx3_ee::s11::f_00354ea8__generated),
        (fk_00354ef8, PV_00354EF8, 0x00354ef8, ssx3_ee::s11::OVERRIDE_00354EF8, ssx3_ee::s11::f_00354ef8__generated),
        (fk_0026ded8, PV_0026DED8, 0x0026ded8, ssx3_ee::s07::OVERRIDE_0026DED8, ssx3_ee::s07::f_0026ded8__generated),
        (fk_0026ea68, PV_0026EA68, 0x0026ea68, ssx3_ee::s07::OVERRIDE_0026EA68, ssx3_ee::s07::f_0026ea68__generated),
        (fk_00317d70, PV_00317D70, 0x00317d70, ssx3_ee::s10::OVERRIDE_00317D70, ssx3_ee::s10::f_00317d70__generated),
        (fk_00342d10, PV_00342D10, 0x00342d10, ssx3_ee::s11::OVERRIDE_00342D10, ssx3_ee::s11::f_00342d10__generated),
        (fk_00341c80, PV_00341C80, 0x00341c80, ssx3_ee::s11::OVERRIDE_00341C80, ssx3_ee::s11::f_00341c80__generated),
        (fk_00359270, PV_00359270, 0x00359270, ssx3_ee::s11::OVERRIDE_00359270, ssx3_ee::s11::f_00359270__generated),
        (fk_00358db0, PV_00358DB0, 0x00358db0, ssx3_ee::s11::OVERRIDE_00358DB0, ssx3_ee::s11::f_00358db0__generated),
        (fk_003422e8, PV_003422E8, 0x003422e8, ssx3_ee::s11::OVERRIDE_003422E8, ssx3_ee::s11::f_003422e8__generated),
        (fk_003464e0, PV_003464E0, 0x003464e0, ssx3_ee::s11::OVERRIDE_003464E0, ssx3_ee::s11::f_003464e0__generated),
        (fk_003437c0, PV_003437C0, 0x003437c0, ssx3_ee::s11::OVERRIDE_003437C0, ssx3_ee::s11::f_003437c0__generated),
        (fk_00341548, PV_00341548, 0x00341548, ssx3_ee::s11::OVERRIDE_00341548, ssx3_ee::s11::f_00341548__generated),
        (fk_0034cbe8, PV_0034CBE8, 0x0034cbe8, ssx3_ee::s11::OVERRIDE_0034CBE8, ssx3_ee::s11::f_0034cbe8__generated),
        (fk_0034ae68, PV_0034AE68, 0x0034ae68, ssx3_ee::s11::OVERRIDE_0034AE68, ssx3_ee::s11::f_0034ae68__generated),
        (fk_00352168, PV_00352168, 0x00352168, ssx3_ee::s11::OVERRIDE_00352168, ssx3_ee::s11::f_00352168__generated),
        (fk_00357918, PV_00357918, 0x00357918, ssx3_ee::s11::OVERRIDE_00357918, ssx3_ee::s11::f_00357918__generated),
        (fk_00358588, PV_00358588, 0x00358588, ssx3_ee::s11::OVERRIDE_00358588, ssx3_ee::s11::f_00358588__generated),
        (fk_00350fd8, PV_00350FD8, 0x00350fd8, ssx3_ee::s11::OVERRIDE_00350FD8, ssx3_ee::s11::f_00350fd8__generated),
        (fk_0034ed88, PV_0034ED88, 0x0034ed88, ssx3_ee::s11::OVERRIDE_0034ED88, ssx3_ee::s11::f_0034ed88__generated),
        (fk_003430d0, PV_003430D0, 0x003430d0, ssx3_ee::s11::OVERRIDE_003430D0, ssx3_ee::s11::f_003430d0__generated),
        (fk_00350f08, PV_00350F08, 0x00350f08, ssx3_ee::s11::OVERRIDE_00350F08, ssx3_ee::s11::f_00350f08__generated),
        (fk_00356e60, PV_00356E60, 0x00356e60, ssx3_ee::s11::OVERRIDE_00356E60, ssx3_ee::s11::f_00356e60__generated),
        (fk_00348fa0, PV_00348FA0, 0x00348fa0, ssx3_ee::s11::OVERRIDE_00348FA0, ssx3_ee::s11::f_00348fa0__generated),
        (fk_00349db0, PV_00349DB0, 0x00349db0, ssx3_ee::s11::OVERRIDE_00349DB0, ssx3_ee::s11::f_00349db0__generated),
        (fk_00350b98, PV_00350B98, 0x00350b98, ssx3_ee::s11::OVERRIDE_00350B98, ssx3_ee::s11::f_00350b98__generated),
        (fk_003506d8, PV_003506D8, 0x003506d8, ssx3_ee::s11::OVERRIDE_003506D8, ssx3_ee::s11::f_003506d8__generated),
        (fk_00355118, PV_00355118, 0x00355118, ssx3_ee::s11::OVERRIDE_00355118, ssx3_ee::s11::f_00355118__generated),
        (fk_003a6800, PV_003A6800, 0x003a6800, ssx3_ee::s13::OVERRIDE_003A6800, ssx3_ee::s13::f_003a6800__generated),
        (fk_0026e9b0, PV_0026E9B0, 0x0026e9b0, ssx3_ee::s07::OVERRIDE_0026E9B0, ssx3_ee::s07::f_0026e9b0__generated),
        (fk_00317908, PV_00317908, 0x00317908, ssx3_ee::s10::OVERRIDE_00317908, ssx3_ee::s10::f_00317908__generated),
        (fk_002c03e8, PV_002C03E8, 0x002c03e8, ssx3_ee::s08::OVERRIDE_002C03E8, ssx3_ee::s08::f_002c03e8__generated),
        (fk_0014dc80, PV_0014DC80, 0x0014dc80, ssx3_ee::s01::OVERRIDE_0014DC80, ssx3_ee::s01::f_0014dc80__generated),
        (fk_0014dfa8, PV_0014DFA8, 0x0014dfa8, ssx3_ee::s01::OVERRIDE_0014DFA8, ssx3_ee::s01::f_0014dfa8__generated),
        (fk_002d9d68, PV_002D9D68, 0x002d9d68, ssx3_ee::s09::OVERRIDE_002D9D68, ssx3_ee::s09::f_002d9d68__generated),
        (fk_0030bd20, PV_0030BD20, 0x0030bd20, ssx3_ee::s10::OVERRIDE_0030BD20, ssx3_ee::s10::f_0030bd20__generated),
        (fk_00229e58, PV_00229E58, 0x00229e58, ssx3_ee::s05::OVERRIDE_00229E58, ssx3_ee::s05::f_00229e58__generated),
        (fk_00344240, PV_00344240, 0x00344240, ssx3_ee::s11::OVERRIDE_00344240, ssx3_ee::s11::f_00344240__generated),
        (fk_00357d28, PV_00357D28, 0x00357d28, ssx3_ee::s11::OVERRIDE_00357D28, ssx3_ee::s11::f_00357d28__generated),
        (fk_0026ddc0, PV_0026DDC0, 0x0026ddc0, ssx3_ee::s07::OVERRIDE_0026DDC0, ssx3_ee::s07::f_0026ddc0__generated),
        (fk_0026e340, PV_0026E340, 0x0026e340, ssx3_ee::s07::OVERRIDE_0026E340, ssx3_ee::s07::f_0026e340__generated),
        (fk_00103578, PV_00103578, 0x00103578, ssx3_ee::s00::OVERRIDE_00103578, ssx3_ee::s00::f_00103578__generated),
        (fk_0026de58, PV_0026DE58, 0x0026de58, ssx3_ee::s07::OVERRIDE_0026DE58, ssx3_ee::s07::f_0026de58__generated),
        (fk_0012b788, PV_0012B788, 0x0012b788, ssx3_ee::s00::OVERRIDE_0012B788, ssx3_ee::s00::f_0012b788__generated),
        (fk_0022e840, PV_0022E840, 0x0022e840, ssx3_ee::s05::OVERRIDE_0022E840, ssx3_ee::s05::f_0022e840__generated),
    }

    // --- Fixtures. -------------------------------------------------------------------------------

    /// `n` snapshots linked at `+0x14` / `+0x18` with the given frames; the list at `LIST`
    /// (`{ head, tail, count }`). Returns the node addresses.
    fn snapshots(c: &mut Cpu, frames: &[u32]) -> Vec<u32> {
        let n = frames.len();
        let nodes: Vec<u32> = (0..n as u32).map(|i| SNAPS + 0x40 * i).collect();
        for i in 0..n {
            let next = if i + 1 < n { nodes[i + 1] } else { 0 };
            let prev = if i > 0 { nodes[i - 1] } else { 0 };
            put32(c, nodes[i] + S_NEXT, next);
            put32(c, nodes[i] + S_PREV, prev);
            put32(c, nodes[i] + S_FRAME, frames[i]);
        }
        put32(c, LIST + L_HEAD, nodes[0]);
        put32(c, LIST + L_TAIL, nodes[n - 1]);
        put32(c, LIST + L_COUNT, n as u32);
        nodes
    }

    /// One snapshot at `SNAPS` for the finders to answer, its links and frame random.
    fn found(c: &mut Cpu, r: &mut Rng) {
        let next = pick(r, &[0, SNAPS + 0x40]);
        let prev = pick(r, &[0, SNAPS + 0x80]);
        put32(c, SNAPS + S_NEXT, next);
        put32(c, SNAPS + S_PREV, prev);
        let frame = r.next_u32();
        put32(c, SNAPS + S_FRAME, frame);
        put32(c, A_FOUND, SNAPS);
    }

    #[test]
    fn snapshot_list_ctor_boundary() {
        store_v0!(o, ssx3_ee::s07::f_0026e5a8__generated);
        store_v0!(t, a_snapshot_list_ctor);
        run(o, t, 0x0026_e5a8, 40, fakes::kernel_map, &|c, r, _| {
            for w in 0..4 {
                put32(c, LIST + 4 * w, r.next_u32());
            }
            args(c, &[LIST]);
        });
    }

    #[test]
    fn snapshot_list_clear_boundary() {
        run(
            ssx3_ee::s07::f_0026e5c0__generated,
            a_snapshot_list_clear,
            0x0026_e5c0,
            40,
            fakes::kernel_map,
            &|c, r, _| {
                for w in 0..4 {
                    put32(c, LIST + 4 * w, r.next_u32());
                }
                args(c, &[LIST]);
            },
        );
    }

    /// Lists of one to four nodes; the node removed is the only one, the head, the tail or one in
    /// the middle (the count a real count or random).
    #[test]
    fn snapshot_list_remove_boundary() {
        store_v0!(o, ssx3_ee::s07::f_0026e608__generated);
        store_v0!(t, a_snapshot_list_remove);
        run(o, t, 0x0026_e608, SEEDS, fakes::kernel_map, &|c, r, _| {
            let n = 1 + r.next_u32() as usize % 4;
            let frames: Vec<u32> = (0..n).map(|_| r.next_u32()).collect();
            let nodes = snapshots(c, &frames);
            if r.next_u32() % 4 == 0 {
                let count = r.next_u32();
                put32(c, LIST + L_COUNT, count);
            }
            let node = nodes[r.next_u32() as usize % n];
            args(c, &[LIST, node]);
        });
    }

    #[test]
    fn snapshot_list_pop_front_boundary() {
        store_v0!(o, ssx3_ee::s07::f_0026e670__generated);
        store_v0!(t, a_snapshot_list_pop_front);
        run(o, t, 0x0026_e670, SEEDS, fakes::kernel_map, &|c, r, _| {
            arm(c);
            let n = 1 + r.next_u32() as usize % 4;
            let frames: Vec<u32> = (0..n).map(|_| r.next_u32()).collect();
            snapshots(c, &frames);
            args(c, &[LIST]);
        });
    }

    /// Lists of one to five nodes with frames from a small signed set (equal, smaller, greater,
    /// negative) and a frame to find from the same set: the last node, an equal one, the one
    /// before a greater one, and the walk past nodes whose frame is greater.
    #[test]
    fn snapshot_list_find_by_frame_boundary() {
        store_v0!(o, ssx3_ee::s07::f_0026e6a0__generated);
        store_v0!(t, a_snapshot_list_find_by_frame);
        run(o, t, 0x0026_e6a0, 400, fakes::kernel_map, &|c, r, _| {
            let set = [
                0xffff_fff0u32,
                0,
                1,
                2,
                3,
                5,
                10,
                100,
                0x8000_0000,
                0x7fff_ffff,
            ];
            let n = 1 + r.next_u32() as usize % 5;
            let frames: Vec<u32> = (0..n).map(|_| pick(r, &set)).collect();
            snapshots(c, &frames);
            let frame = pick(r, &set);
            args(c, &[LIST, frame]);
        });
    }

    /// The found snapshot with and without a successor.
    #[test]
    fn replay_find_next_snapshot_boundary() {
        store_v0!(o, ssx3_ee::s07::f_0026e468__generated);
        store_v0!(t, a_find_next_snapshot);
        run(o, t, 0x0026_e468, SEEDS, fakes::kernel_map, &|c, r, _| {
            arm(c);
            found(c, r);
            let frame = r.next_u32();
            args(c, &[SELF, frame]);
        });
    }

    /// The found snapshot with and without a predecessor.
    #[test]
    fn replay_find_prev_snapshot_boundary() {
        store_v0!(o, ssx3_ee::s07::f_0026e490__generated);
        store_v0!(t, a_find_prev_snapshot);
        run(o, t, 0x0026_e490, SEEDS, fakes::kernel_map, &|c, r, _| {
            arm(c);
            found(c, r);
            let frame = r.next_u32();
            args(c, &[SELF, frame]);
        });
    }

    /// Both run lists, one of them or neither set.
    #[test]
    fn replay_snap_to_snapshot_boundary() {
        run(
            ssx3_ee::s07::f_0026e4b8__generated,
            a_snap_to_snapshot,
            0x0026_e4b8,
            SEEDS,
            fakes::kernel_map,
            &|c, r, _| {
                arm(c);
                found(c, r);
                let index = r.next_u32();
                put32(c, SELF + R_SNAPSHOT_INDEX, index);
                let a = pick(r, &[0, DATA + 0x5000]);
                let b = pick(r, &[0, DATA + 0x5100]);
                put32(c, SELF + R_RUN_LISTS, a);
                put32(c, SELF + R_RUN_LISTS + 4, b);
                args(c, &[SELF]);
            },
        );
    }

    #[test]
    fn replay_seek_next_snapshot_boundary() {
        run(
            ssx3_ee::s07::f_0026e528__generated,
            a_seek_next_snapshot,
            0x0026_e528,
            SEEDS,
            map_snap,
            &|c, r, _| {
                arm(c);
                found(c, r);
                let index = r.next_u32();
                put32(c, SELF + R_SNAPSHOT_INDEX, index);
                args(c, &[SELF]);
            },
        );
    }

    #[test]
    fn replay_seek_prev_snapshot_boundary() {
        run(
            ssx3_ee::s07::f_0026e568__generated,
            a_seek_prev_snapshot,
            0x0026_e568,
            SEEDS,
            map_snap,
            &|c, r, _| {
                arm(c);
                found(c, r);
                let index = r.next_u32();
                put32(c, SELF + R_SNAPSHOT_INDEX, index);
                args(c, &[SELF]);
            },
        );
    }

    /// Rider present and absent; slot indices below 8, up to 31 and past 32 (the shift wraps).
    #[test]
    fn replay_highlight_slot_clear_boundary() {
        run(
            ssx3_ee::s07::f_0026e800__generated,
            a_highlight_slot_clear,
            0x0026_e800,
            SEEDS,
            fakes::kernel_map,
            &|c, r, _| {
                let rider = pick(r, &[0, RIDER]);
                put32(c, SELF + H_RIDER, rider);
                let index = pick(r, &[0, 1, 3, 7, 8, 31, 32, 33, 0xffff_ffff]);
                put32(c, SELF + H_INDEX, index);
                let word = r.next_u32();
                put32(c, RIDER + 0x1c, word);
                args(c, &[SELF]);
            },
        );
    }

    #[test]
    fn replay_highlight_slot_detach_boundary() {
        run(
            ssx3_ee::s07::f_0026e7f8__generated,
            a_highlight_slot_detach,
            0x0026_e7f8,
            40,
            fakes::kernel_map,
            &|c, r, _| {
                let rider = r.next_u32();
                put32(c, SELF + H_RIDER, rider);
                args(c, &[SELF]);
            },
        );
    }

    #[test]
    fn replay_stream_ctor_boundary() {
        store_v0!(o, ssx3_ee::s07::f_0026e8e0__generated);
        store_v0!(t, a_replay_stream_ctor);
        run(o, t, 0x0026_e8e0, 40, fakes::kernel_map, &|c, r, _| {
            for w in 0..6 {
                put32(c, STREAM + 4 * w, r.next_u32());
            }
            args(c, &[STREAM]);
        });
    }

    /// The data block copied with the slot's data (`slot + 4`) and the source 8-aligned or only
    /// word-aligned (the two copy loops of the old body), and overlapping the destination; the
    /// slot index below 8, past 8 and past 32.
    #[test]
    fn replay_highlight_slot_begin_boundary() {
        run(
            ssx3_ee::s07::f_0026e6e0__generated,
            a_highlight_slot_begin,
            0x0026_e6e0,
            SEEDS,
            fakes::kernel_map,
            &|c, r, _| {
                arm(c);
                for w in 0..0x60 {
                    put32(c, SELF + 4 * w, r.next_u32());
                    put32(c, SRC + 4 * w, r.next_u32());
                }
                let flags = r.next_u32();
                put32(c, RIDER + 0x1c, flags);
                let slot_at = SELF + pick(r, &[0, 4]);
                let index = pick(r, &[0, 1, 5, 7, 8, 20, 31, 32, 0xffff_ffff]);
                put32(c, slot_at + H_INDEX, index);
                let src = match r.next_u32() % 4 {
                    0 => SRC,
                    1 => SRC + 4,
                    2 => slot_at + H_DATA + 4 * (1 + r.next_u32() % 12),
                    _ => SRC + 8,
                };
                args(c, &[slot_at, RIDER, src]);
            },
        );
    }

    /// Modes 0 and non-zero; distance differences zero, small (the speed scaling when the speed
    /// is at least 5.0, else the time), large and negative; time differences zero and not.
    #[test]
    fn replay_highlight_slot_score_boundary() {
        store_v0!(o, ssx3_ee::s07::f_0026e838__generated);
        store_v0!(t, a_highlight_slot_score);
        run(o, t, 0x0026_e838, 600, fakes::kernel_map, &|c, r, _| {
            arm(c);
            let base = r.next_u32() % 5000;
            let off = pick(r, &[0, 1, 999, 1000, 5000, 0xffff_ffff, 0xffff_f830]);
            put32(c, SELF + H_DISTANCE, base);
            put32(c, OTHER + D_DISTANCE, base.wrapping_add(off));
            let tbase = r.next_u32() % 5000;
            let toff = pick(r, &[0, 1, 77, 0xffff_ffff, 0xffff_f830]);
            put32(c, SELF + H_TIME, tbase);
            put32(c, OTHER + D_TIME, tbase.wrapping_add(toff));
            let x = r.edge_f32();
            let speed = pick(
                r,
                &[
                    0,
                    0x4040_0000,
                    0x40a0_0000,
                    0x40a0_0001,
                    0x4120_0000,
                    0x7f7f_ffff,
                    0xc0a0_0000,
                    x,
                ],
            );
            put32(c, OTHER + D_SPEED, speed);
            let (rider, index) = (r.next_u32(), r.next_u32());
            put32(c, SELF + H_RIDER, rider);
            put32(c, SELF + H_INDEX, index);
            let mode = pick(r, &[0, 1, 1, 5]);
            args(c, &[SELF, OTHER, mode]);
        });
    }

    /// No, one and several processes; each process's vtable delta random.
    #[test]
    fn world_state_notify_objects_restored_boundary() {
        run(
            ssx3_ee::s07::f_0026de58__generated,
            a_notify_objects_restored,
            0x0026_de58,
            SEEDS,
            map_notify,
            &|c, r, _| {
                arm(c);
                let n = pick(r, &[0, 1, 2, 3]);
                for i in 0..n {
                    let node = NODES + 0x100 * i;
                    let next = if i + 1 < n {
                        NODES + 0x100 * (i + 1)
                    } else {
                        0
                    };
                    put32(c, node + NODE_VTABLE, NODE_VT);
                    put32(c, node + 0x40, next);
                }
                put32(c, NODE_HEAD, if n > 0 { NODES } else { 0 });
                slot(c, r, NODE_VT, 0x18, fakes::FAKE);
                let (this, arg) = (r.next_u32(), r.next_u32());
                args(c, &[this, arg]);
            },
        );
    }

    /// Object counts 0, 1, 2, 3 and (not positive) negative and `i32::MIN`.
    #[test]
    fn world_state_read_objects_boundary() {
        run(
            ssx3_ee::s07::f_0026ddc0__generated,
            a_read_objects,
            0x0026_ddc0,
            SEEDS,
            map_read_objects,
            &|c, r, _| {
                arm(c);
                stream(c, r);
                let count = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 0x8000_0000]);
                script(c, &[count]);
                let (this, bucket) = (r.next_u32(), r.next_u32());
                args(c, &[this, bucket, STREAM]);
            },
        );
    }

    /// Every node type (the jump table is the game's: 0 to 22, the two without a constructor,
    /// the dead-fade type with and without an object) and the types outside the table (23,
    /// negative, large).
    #[test]
    fn world_state_create_object_boundary() {
        run(
            ssx3_ee::s07::f_0026ded8__generated,
            a_create_object,
            0x0026_ded8,
            400,
            map_create,
            &|c, r, _| {
                elf_image(c);
                arm(c);
                let ty = match r.next_u32() % 30 {
                    t @ 0..=22 => t,
                    23 => 23,
                    24 => 0xffff_ffff,
                    25 => 0xffff_8000,
                    26 => 0x7fff_ffff,
                    _ => 22,
                };
                put32(c, A_TYPE, ty);
                let object = pick(r, &[0, DF_OBJ]);
                put32(c, A_DEAD_FADE, object);
                put32(c, DF_OBJ + NODE_VTABLE, DF_VT);
                slot(c, r, DF_VT, 8, fakes::FAKE);
                let (this, bucket) = (r.next_u32(), r.next_u32());
                args(c, &[this, bucket, STREAM]);
            },
        );
    }

    /// Counts 0, 1, 2, 3 and negative; handles whose set is missing, whose reference is empty or
    /// not.
    #[test]
    fn world_state_read_dead_objects_boundary() {
        run(
            ssx3_ee::s07::f_0026e340__generated,
            a_read_dead_objects,
            0x0026_e340,
            SEEDS,
            map_read_dead,
            &|c, r, _| {
                arm(c);
                stream(c, r);
                put32(c, HANDLE_TABLES, TABLES);
                put32(c, TABLES, LEVEL1);
                put32(c, LEVEL1 + 8, SETS);
                for k in 0..4 {
                    let set = if r.next_u32() % 4 == 0 { 0 } else { SET };
                    put32(c, SETS + 4 * k, set);
                }
                put32(c, SET + 0x1c, REFS);
                for j in 0..4 {
                    let x = r.next_u32();
                    let e = pick(r, &[0, 0xff, 0x100, 0x1234_5600, 0xffff_ff00, x]);
                    put32(c, REFS + 4 * j, e);
                }
                let count = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
                let mut words = vec![count];
                for _ in 0..3 {
                    words.push((r.next_u32() % 4) | ((r.next_u32() % 4) << 8));
                }
                script(c, &words);
                let this = r.next_u32();
                args(c, &[this, STREAM]);
            },
        );
    }

    /// The straight-line restore: the game, AI and stream vtables with random deltas, the
    /// manager globals random.
    #[test]
    fn world_state_read_boundary() {
        run(
            ssx3_ee::s07::f_0026dbf0__generated,
            a_world_state_read,
            0x0026_dbf0,
            60,
            map_read,
            &|c, r, _| {
                arm(c);
                stream(c, r);
                put32(c, SSX_APP, APP);
                put32(c, APP + APP_GAME, GAME);
                put32(c, GAME, GAME_VT);
                slot(c, r, GAME_VT, 0x48, fakes::FAKE);
                put32(c, GAME + GAME_AI, AI);
                put32(c, AI + AI_VTABLE, AI_VT);
                slot(c, r, AI_VT, 0x40, fakes::FAKE);
                for at in [
                    AI + AI_FOCUS,
                    GAME + GAME_VIEWS,
                    HANDLE_TABLES,
                    WSCRIPT_MAN,
                    CROWD2D_MAN,
                    CROWD3D_MAN,
                    PARTICLE_MAN,
                ] {
                    let v = r.next_u32();
                    put32(c, at, v);
                }
                let words = [r.next_u32(), r.next_u32(), r.next_u32()];
                script(c, &words);
                let this = r.next_u32();
                args(c, &[this, STREAM]);
            },
        );
    }
}
