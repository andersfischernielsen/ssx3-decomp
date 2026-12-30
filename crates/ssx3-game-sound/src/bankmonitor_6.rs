//! `bankmonitor_6` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-6`):
//! `PATH_TrackQueueNode` (walk a track's control nodes to the next playable node) and
//! `PATH_TrackAdvance` (advance a voice to its next node and submit its queue).
//!
//! The PATH state (`PATH_STATE_PTR`), node pool/index/branch/event tables and event maps stay in
//! guest RAM at their addresses and layouts, through the named offsets below; the voices are typed
//! (`ssx3_game_base::pathfinder::PathTrack`). Calls to `PATH_RemapNode`, `PATH_SelectBranch`,
//! `PATH_QueueAppend`, `PATHI_copyevent`, `PATH_AddEventToMaps`, `memset`, `PATH_PostNodeEvents`,
//! `PATH_TrackQueueNode` and `PATH_TrackSubmitQueue` stay calls by address (`gcall`), so the call
//! logs match the generated bodies and the replacements installed over them are still reached.
//!
//! `PATH_TrackQueueNode` builds an event and the header of a queue for it on the stack and lends
//! them to `memset`, `PATH_QueueAppend` and `PATHI_copyevent`. It reads nothing back: what the
//! game finds in its saved velocity after that is a constant ([`QUEUED_VELOCITY`]).
//! `PATH_TrackAdvance` keeps the voice it may have to restore as a Rust value (a copy of all its
//! bytes, taken and put back through a window on the typed track).
//!
//! No floats are computed here. Not reproduced on purpose: cycle charges, register saves, and
//! stale argument registers for callees that ignore them. Kernel services: none.

use crate::abi::{arg64, ret, set_ret};
use crate::bankmonitor_12::{restore_voice, snapshot_voice};
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::guest_call::call_words;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::pathfinder::{PathTrack, read_track, with_track};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

const PATH_REMAP_NODE: u32 = 0x003d_3c90;
const PATH_SELECT_BRANCH: u32 = 0x003d_37a0;
#[cfg(test)]
const PATH_QUEUE_APPEND: u32 = 0x003d_0b18;
const PATHI_COPY_EVENT: u32 = 0x003d_2068;
const PATH_ADD_EVENT_TO_MAPS: u32 = 0x003d_1f80;
#[cfg(test)]
const MEMSET: u32 = 0x0041_6210;

const PTA_TRACK_QUEUE_NODE: u32 = 0x003d_3900;
const PTA_POST_NODE_EVENTS: u32 = 0x003d_4050;
const PTA_TRACK_SUBMIT_QUEUE: u32 = 0x003d_41a8;

// --- Guest data and offsets. -----------------------------------------------------------------

/// Path state pointer (the selected player's state) and its global fields.
const PATH_STATE_PTR: u32 = 0x0044_f420;
const PATH_NODE_CALLBACK: u32 = 0x0044_f424;
const PATH_NODE_CALLBACK_ARG: u32 = 0x0044_f430;
const PATH_TRACK_TIME: u32 = 0x0044_f438;

/// Event maps base (the handle at `+0x30`).
const PATH_EVENT_MAPS: u32 = 0x0051_7610;

/// Path state fields.
const PATH_NODES: u32 = 0x34;
const PATH_NODE_INDEX: u32 = 0x38;
const PATH_BRANCH_INDEX: u32 = 0x40;
const PATH_EVENT_TABLE: u32 = 0x54;
const PATH_VOICES: u32 = 0x58;
const PATH_EVENT_WRITE: u32 = 0x91c;

/// Voice (`PathTrack`) fields the fixtures write: the velocity is `control`, the repeat node
/// `fixed`, the chord flag `streamed`, the current node record `header` and the node `node`.
#[cfg(test)]
const PATH_VOICE_FLAGS: u32 = 0x20;
#[cfg(test)]
const PATH_VOICE_CHORD: u32 = 0x2f;
#[cfg(test)]
const PATH_VOICE_NODE: u32 = 0x2c;
#[cfg(test)]
const PATH_VOICE_CUR_NODE: u32 = 0x36;

// --- Helpers. --------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Node record pointer for node index `k` in `state`: `nodes + 4 * (short)index[k]`.
fn path_node(c: &mut Cpu, state: u32, k: i32) -> u32 {
    let index_table = rd32(c, state.wrapping_add(PATH_NODE_INDEX));
    let nodes = rd32(c, state.wrapping_add(PATH_NODES));
    let at = index_table.wrapping_add((k as u32).wrapping_shl(1));
    let off = (c.lh(at) as i16 as i32).wrapping_shl(2) as u32;
    nodes.wrapping_add(off)
}

/// `vel = (track time / 23) & 0x7f`.
fn path_vel_from_time(c: &mut Cpu) -> u32 {
    (rd32(c, PATH_TRACK_TIME) / 23) & 0x7f
}

// --- PATH_TrackQueueNode (0x3d3900). ---------------------------------------------------------

/// The first word of every event queued here: whom it is for.
const EVENT_MASK: u32 = 0x1f00_0001;
/// The game keeps the velocity in the stack slot where `PATH_QueueAppend` puts the first event of
/// a queue, and takes it from there after each branch: once an event was queued, it is that
/// event's first word.
const QUEUED_VELOCITY: u32 = EVENT_MASK;
/// How long an event is queued, in milliseconds.
const EVENT_MS: u32 = 0x25a0;

/// A node's event: bits 10 to 14 of its `+8` word, from 1.
const NODE_EVENT: u32 = 0x7c00;

/// Queues the event of the node at `node` for all tracks, if the node has one. Returns whether it
/// has.
fn queue_node_event(c: &mut Cpu, node: u32) -> R<bool> {
    if rd32(c, node.wrapping_add(8)) & NODE_EVENT == 0 {
        return Ok(false);
    }
    // The event, the queue header and the queue's first slot, as in the game's frame:
    // `PATH_QueueAppend` and `PATHI_copyevent` get their addresses, and the append writes the
    // event into the slot after the header.
    lend(c, 0x30, |c, event| {
        let queue = event.wrapping_add(0x10);
        ssx3_game_libc::mem::call_memset(c, queue, 0, 0x10)?;
        ssx3_game_libc::mem::call_memset(c, event, 0, 0x10)?;
        let map = rd32(c, PATH_STATE_PTR);
        let table = rd32(c, map.wrapping_add(PATH_EVENT_TABLE));
        let index = (rd32(c, node.wrapping_add(8)) & NODE_EVENT) >> 10;
        let flags = rd32(c, table.wrapping_add(4 * index).wrapping_sub(4));
        let at = |offset: u32| event.wrapping_add(offset);
        let start = rd32(c, PATH_TRACK_TIME).wrapping_add(EVENT_MS);
        wr32(c, at(0), EVENT_MASK);
        wr32(c, at(4), start);
        c.sb(at(8), 0xff);
        c.sb(at(9), 6);
        c.sb(at(0xc), if flags & 0x80 != 0 { 100 } else { 0 });
        let index = index.wrapping_sub(1) & 0x7f;
        c.sb(at(0xd), (flags & 0x80 | index).into());
        c.sh(at(0xe), EVENT_MS.into());
        wr32(c, queue.wrapping_add(4), EVENT_MS);
        crate::path_events::call_append_event(c, queue, event)?;
        let copy = call_words(c, PATHI_COPY_EVENT, &[sx(queue)])?;
        let handle = c.lw(PATH_EVENT_MAPS.wrapping_add(0x30));
        call_words(c, PATH_ADD_EVENT_TO_MAPS, &[handle, copy])?;
        Ok(true)
    })
}

/// `short PATH_TrackQueueNode(int track, int node, int vel)` (0x3d3900): walks the track's node
/// graph from `node` (remapped through the track, `k`), handling the control nodes (type <= 0):
/// type 0 makes the node current on its voice, queues its event (if any) and calls the node
/// callback; -1 sets the voice's repeat count once per node; -2 and type-0 nodes with the time
/// flag take the velocity from the track time; -3 adds a branch event to the event maps. Each
/// step picks the next node with `PATH_SelectBranch`; returns the first playable node (type > 0),
/// remapped.
pub fn path_track_queue_node(c: &mut Cpu, track: u64, node: u64, vel: u64) -> R<i16> {
    let mut kept_velocity = vel as u32;
    let mut velocity = vel;
    let mut k = call_words(c, PATH_REMAP_NODE, &[track, node])? as i16 as i32;
    let state = rd32(c, PATH_STATE_PTR);
    let mut e = path_node(c, state, k);
    let voice_idx = (c.lhu(e.wrapping_add(2)) & 0x1f) as u32;
    let voices = state.wrapping_add(PATH_VOICES);
    let voice = rd32(c, voices.wrapping_add(4 * voice_idx));
    let mut ty = c.lh(e) as i16;

    while ty <= 0 {
        match ty {
            0 => {
                with_track(c, voice, |t| t.header = e);
                if queue_node_event(c, e)? {
                    kept_velocity = QUEUED_VELOCITY;
                }
                if rd32(c, e.wrapping_add(4)) & 0x000e_0000 == 0x0002_0000 {
                    velocity = path_vel_from_time(c).into();
                }
                let callback = rd32(c, PATH_NODE_CALLBACK);
                if callback != 0 {
                    let callback_arg = rd32(c, PATH_NODE_CALLBACK_ARG);
                    gcall(c, callback, [callback_arg, k as u32])?;
                }
            }
            -1 => {
                let w = rd32(c, e);
                if w & 0xf000_0000 != 0 {
                    let voice_node = read_track(c, voice, |t| t.fixed as i16 as i32);
                    if k != voice_node {
                        let count = w >> 28;
                        with_track(c, voice, |t| {
                            t.fixed = k as u16;
                            t.flags = (t.flags & 0xffff_fff0) | count;
                        });
                    }
                }
            }
            -2 => {
                velocity = path_vel_from_time(c).into();
            }
            -3 => {
                let state = rd32(c, PATH_STATE_PTR);
                let branch_index = rd32(c, state.wrapping_add(PATH_BRANCH_INDEX));
                let w_c = rd32(c, e.wrapping_add(0xc));
                let nodes = rd32(c, state.wrapping_add(PATH_NODES));
                let off = (w_c >> 1) & 0x1ffe;
                let idx = c.lh(branch_index.wrapping_add(off)) as i16 as i32;
                let ptr = nodes.wrapping_add((idx.wrapping_shl(2)) as u32);
                let handle = rd32(c, state.wrapping_add(0x30));
                crate::bankmonitor_16::call_path_add_event_to_maps(c, handle, ptr)?;
            }
            _ => {}
        }

        let next = call_words(c, PATH_SELECT_BRANCH, &[sx(k as u32), velocity])?;
        velocity = sx(kept_velocity);
        k = call_words(c, PATH_REMAP_NODE, &[track, next])? as i16 as i32;
        let state = rd32(c, PATH_STATE_PTR);
        e = path_node(c, state, k);
        ty = c.lh(e) as i16;
        if ty > 0 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x003d_3998);
        }
    }

    let node = call_words(c, PATH_REMAP_NODE, &[track, sx(k as u32)])?;
    Ok(node as i16)
}

// --- PATH_TrackAdvance (0x3d3d20). ------------------------------------------------------------

/// `void PATH_TrackAdvance(int voice)` (0x3d3d20): advances a voice to its next node. Saves the
/// voice and the event write pointer; repeats the current node while its repeat count allows
/// (`wC & 2`, count <= rows * columns of w4), else selects the branch for the voice's velocity and
/// queues the path to the next playable node. A node owned by another voice only posts its events
/// (the voice stops: node -1); otherwise the voice moves there and submits its queue, and a failed
/// submit (negative, not -9999) restores the saved voice and pointer.
pub fn path_track_advance(c: &mut Cpu, voice_index: u32) -> R<()> {
    let state = rd32(c, PATH_STATE_PTR);
    let old_write = rd32(c, state.wrapping_add(PATH_EVENT_WRITE));
    let voices = state.wrapping_add(PATH_VOICES);
    let v = rd32(c, voices.wrapping_add(voice_index.wrapping_shl(2)));
    let aligned = (v & 7) == 0;
    let head = if aligned { 0x003d_3dc4 } else { 0x003d_3d6c };
    // The copy reads the whole record as bytes.
    let saved = c.peek_span(v, PathTrack::SIZE, |c| snapshot_voice(c, v, aligned, head));

    let state = rd32(c, PATH_STATE_PTR);
    let (cur_node, flags, chord) =
        read_track(c, v, |t| (t.node as i64 as u64, t.flags, t.streamed as u32));
    let node_rec = path_node(c, state, cur_node as i32);
    let plays = (flags << 23) as i32 >> 27;
    let mut next_plays = if chord != 0 { 1 } else { -1 };
    let mut next = u64::MAX;
    let mut repeats = false;
    if plays > 0 && rd32(c, node_rec.wrapping_add(0xc)) & 2 != 0 {
        let grid = rd32(c, node_rec.wrapping_add(4));
        repeats = (grid >> 20 & 0xf) * (grid >> 24 & 0xf) >= plays as u32;
    }
    if repeats {
        next = cur_node;
        next_plays = plays;
    } else if cur_node as i64 >= 0 {
        let vel = read_track(c, v, |t| t.control as u64);
        next = call_words(c, PATH_SELECT_BRANCH, &[cur_node, vel])?;
    }
    if next as i64 >= 0 {
        let (track, vel) = read_track(c, v, |t| (t.node as i64 as u64, t.control as u64));
        next = call_words(c, PTA_TRACK_QUEUE_NODE, &[track, next, vel])?;
    }

    let state = rd32(c, PATH_STATE_PTR);
    let node_rec = path_node(c, state, next as i32);
    let slot = c.lhu(node_rec.wrapping_add(2)) as u32 & 0x1f;
    let owner = rd32(c, state.wrapping_add(PATH_VOICES + 4 * slot));
    let new_node = if owner != 0 && owner != v {
        -1
    } else {
        next as i16
    };
    with_track(c, v, |t| {
        t.node = new_node;
        t.flags = t.flags & !0x1f0 | (next_plays as u32 & 0x1f) << 4;
    });
    if owner != 0 && owner != v {
        call_words(c, PTA_POST_NODE_EVENTS, &[next])?;
        return Ok(());
    }

    let submitted = call_words(c, PTA_TRACK_SUBMIT_QUEUE, &[sx(v)])? as i64;
    if submitted < 0 && submitted != -9999 {
        let state = rd32(c, PATH_STATE_PTR);
        wr32(c, state.wrapping_add(PATH_EVENT_WRITE), old_write);
        let head = if aligned { 0x003d_3fe8 } else { 0x003d_3f90 };
        c.lend_span(v, PathTrack::SIZE, |c| {
            restore_voice(c, v, aligned, head, &saved)
        });
    }
    Ok(())
}

// --- Register adapters. ----------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_short(c: &mut Cpu, ra: u64, r: R<i16>) {
    if let Ok(v) = r {
        c.g[RA][0] = ra;
        set_ret(c, v as u32);
        ret(c);
    }
}

fn a_path_track_queue_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_track_queue_node(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_short(c, ra, r);
}

fn a_path_track_advance(c: &mut Cpu) {
    adapt(c, e_path_track_advance)
}

fn e_path_track_advance(c: &mut Cpu, a: &Args) -> Done {
    path_track_advance(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// PATH_TrackQueueNode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_track_queue_node(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d3900;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_track_queue_node)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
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
        let r = path_track_queue_node(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        done_short(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_TrackAdvance called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_track_advance(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d3d20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_track_advance)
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
        let ra = c.g[RA][0];
        let r = path_track_advance(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003d_3900, a_path_track_queue_node, "PATH_TrackQueueNode"),
    (0x003d_3d20, a_path_track_advance, "PATH_TrackAdvance"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{Rng, fill};
    use crate::driver_fakes::{self, BASE, Row, Script, VIRTUAL_A, pick, rand64};
    use crate::path_fakes::{self, MAP, NODE_COUNT, node_at};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2};

    const EVENTS: u32 = BASE + 0x8000;
    const BRANCHES: u32 = BASE + 0x8100;
    /// The voices, the first of them at an odd word in some seeds.
    const VOICES: u32 = BASE + 0x9000;
    const VOICE_STRIDE: u32 = 0x200;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// The map, its voices, events and branch events.
    fn world(c: &mut Cpu, r: &mut Rng) {
        path_fakes::map(c, r);
        fill(c, r, EVENTS, 0x40);
        fill(c, r, VOICES, 0x210);
        for i in 0..0x40 {
            let node = r.next_u32() as u16 % 64;
            c.bus.write16(BRANCHES + 2 * i, node);
        }
        put32(c, MAP + PATH_BRANCH_INDEX, BRANCHES);
        put32(c, MAP + PATH_EVENT_TABLE, EVENTS);
        for i in 0..32 {
            put32(c, MAP + PATH_VOICES + 4 * i, voice_at(i));
        }
    }

    /// The voice in slot `slot`: slots that differ in one bit have different ones.
    fn voice_at(slot: u32) -> u32 {
        VOICES + (slot ^ slot >> 2 ^ slot >> 4) % 4 * VOICE_STRIDE
    }

    /// A walk over up to five control nodes of every kind, with and without events, a time flag, a
    /// callback and a repeat count, to a node that plays. Velocities cover both halves.
    fn queue_node_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        world(c, r);
        path_fakes::event_queue(s);
        s.virtual_lanes(VIRTUAL_A, 2);
        put32(c, PATH_NODE_CALLBACK, pick(r, &[0, VIRTUAL_A]));
        put32(c, PATH_NODE_CALLBACK_ARG, r.next_u32());
        put32(c, PATH_EVENT_MAPS + 0x30, r.next_u32());
        let shift = r.next_u32() % NODE_COUNT;
        let steps = seed % 6;
        for step in 0..=steps {
            let node = node_at(c, (step + shift) % NODE_COUNT);
            let kind: i16 = if step == steps {
                pick(r, &[1, 0x7fff])
            } else {
                pick(r, &[0, 0, 0, -1, -2, -3, -4, i16::MIN])
            };
            c.bus.write16(node, kind as u16);
            let grid = c.bus.read32(node + 4) & !0x000e_0000;
            put32(c, node + 4, grid | pick(r, &[0x2_0000, 0, 0x6_0000]));
            let word = c.bus.read32(node + 8);
            put32(
                c,
                node + 8,
                if r.next_u32() % 3 == 0 {
                    word & !NODE_EVENT
                } else {
                    word
                },
            );
            let word = c.bus.read32(node + 0xc) & !0x3fff;
            put32(c, node + 0xc, word | (r.next_u32() % 0x40) << 2);
            if r.next_u32() % 3 == 0 {
                let slot = u32::from(c.bus.read16(node + 2)) % 32;
                let at = voice_at(slot) + PATH_VOICE_NODE;
                c.bus.write16(at, ((step + shift) % NODE_COUNT) as u16);
            }
        }
        // The node is a signed half; the upper bits of the answer are the callee's.
        let mut nodes = Vec::new();
        for step in 0..=steps {
            let node = u64::from((step + shift) % NODE_COUNT);
            nodes.push(rand64(r) & !0xffff | node);
        }
        nodes.push(rand64(r));
        s.answers(PATH_REMAP_NODE, &nodes);
        if r.next_u32() % 4 == 0 {
            s.store_at(r.next_u32() % 12, PATH_TRACK_TIME, r.next_u32());
        }
        for reg in [A0, A1, A2] {
            c.g[reg][0] = rand64(r);
        }
    }

    #[test]
    fn path_track_queue_node_boundary() {
        driver_fakes::check(Row {
            entry: 0x003d_3900,
            table: TYPED,
            seeds: 1800,
            unwind_seeds: 60,
            fixture: queue_node_fixture,
            exits: &[
                (&[PATH_REMAP_NODE, PATH_REMAP_NODE], None),
                (
                    &[
                        PATH_REMAP_NODE,
                        PATH_SELECT_BRANCH,
                        PATH_REMAP_NODE,
                        PATH_REMAP_NODE,
                    ],
                    None,
                ),
                (
                    &[
                        PATH_REMAP_NODE,
                        VIRTUAL_A,
                        PATH_SELECT_BRANCH,
                        PATH_REMAP_NODE,
                        PATH_REMAP_NODE,
                    ],
                    None,
                ),
                (
                    &[
                        PATH_REMAP_NODE,
                        MEMSET,
                        MEMSET,
                        PATH_QUEUE_APPEND,
                        PATHI_COPY_EVENT,
                        PATH_ADD_EVENT_TO_MAPS,
                        PATH_SELECT_BRANCH,
                        PATH_REMAP_NODE,
                        PATH_REMAP_NODE,
                    ],
                    None,
                ),
            ],
            kept: &[],
            watch: &[path_fakes::GLOBALS],
        });
    }

    /// A voice (aligned or not) in a node or in none, with a repeat count off, below or within the
    /// node's grid; branches and queues that end; a next node owned by nobody, by the voice or by
    /// another; and submits that succeed, are busy or fail after they changed the voice.
    fn advance_fixture(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        world(c, r);
        let voice = VOICES + 4 * (seed % 2);
        let own = r.next_u32() % 32;
        for i in 0..32 {
            let owner = pick(r, &[0, voice, VOICES + VOICE_STRIDE]);
            put32(c, MAP + PATH_VOICES + 4 * i, owner);
        }
        put32(c, MAP + PATH_VOICES + 4 * own, voice);
        // Node -1 has a record too.
        let offsets = c.bus.read32(MAP + PATH_NODE_INDEX);
        c.bus
            .write16(offsets - 2, (4 * (r.next_u32() % NODE_COUNT)) as u16);
        let node = pick(r, &[u32::MAX, 0, 3, 7, NODE_COUNT - 1]);
        c.bus.write16(voice + PATH_VOICE_CUR_NODE, node as u16);
        let chord = pick(r, &[0, 1, 0x80]);
        c.bus.write8(voice + PATH_VOICE_CHORD, chord);
        let plays = pick(r, &[0, 1, 2, 9, 0xf, 0x10, 0x1f]);
        let flags = c.bus.read32(voice + PATH_VOICE_FLAGS) & !0x1f0;
        put32(c, voice + PATH_VOICE_FLAGS, flags | plays << 4);
        for target in [PATH_SELECT_BRANCH, PTA_TRACK_QUEUE_NODE] {
            let next = u64::from(r.next_u32() % NODE_COUNT);
            let wide = u64::from(r.next_u32() >> 1) << 32 | next;
            s.always(target, pick(r, &[u64::MAX, next, next, wide]));
        }
        let wide = 1 << 32 | -9999i32 as u32 as u64;
        let submitted = pick(r, &[0, 5, -9999i64 as u64, -18i64 as u64, u64::MAX, wide]);
        s.always(PTA_TRACK_SUBMIT_QUEUE, submitted);
        let (at, word) = (4 * (r.next_u32() % 0x44), r.next_u32());
        s.effect(PTA_TRACK_SUBMIT_QUEUE, move |c, _| {
            put32(c, voice + at, word);
            put32(c, MAP + PATH_EVENT_WRITE, word);
        });
        if r.next_u32() % 4 == 0 {
            s.store_at(0, voice + PATH_VOICE_FLAGS, r.next_u32());
        }
        c.g[A0][0] = driver_fakes::pointer(r, own);
    }

    #[test]
    fn path_track_advance_boundary() {
        driver_fakes::check(Row {
            entry: 0x003d_3d20,
            table: TYPED,
            seeds: 2400,
            unwind_seeds: 60,
            fixture: advance_fixture,
            exits: &[
                (&[PTA_TRACK_SUBMIT_QUEUE], None),
                (&[PTA_POST_NODE_EVENTS], None),
                (&[PTA_TRACK_QUEUE_NODE, PTA_TRACK_SUBMIT_QUEUE], None),
                (&[PATH_SELECT_BRANCH, PTA_TRACK_SUBMIT_QUEUE], None),
                (
                    &[
                        PATH_SELECT_BRANCH,
                        PTA_TRACK_QUEUE_NODE,
                        PTA_TRACK_SUBMIT_QUEUE,
                    ],
                    None,
                ),
                (
                    &[
                        PATH_SELECT_BRANCH,
                        PTA_TRACK_QUEUE_NODE,
                        PTA_POST_NODE_EVENTS,
                    ],
                    None,
                ),
            ],
            kept: &[],
            watch: &[path_fakes::GLOBALS],
        });
    }
}
