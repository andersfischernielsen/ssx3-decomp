//! `bankmonitor_6` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-6`):
//! `PATH_TrackQueueNode` (walk a track's control nodes to the next playable node) and
//! `PATH_TrackAdvance` (advance a voice to its next node and submit its queue).
//!
//! The PATH state (`PATH_STATE_PTR`), node pool/index/branch/event tables, voices and event maps
//! stay in guest RAM at their addresses and layouts, through the named offsets below. Calls to
//! `PATH_RemapNode`, `PATH_SelectBranch`, `PATH_QueueAppend`, `PATHI_copyevent`,
//! `PATH_AddEventToMaps`, `memset`, `PATH_PostNodeEvents`, `PATH_TrackQueueNode` and
//! `PATH_TrackSubmitQueue` stay calls by address (`gcall`), so the call logs match the generated
//! bodies and the replacements installed over them are still reached.
//!
//! `PATH_TrackQueueNode` builds its 16-byte event and queue header on a scratch frame of the old
//! size (`0xd0`) at the old offsets (event at `frame`, queue header at `frame+0x10`, items from
//! `frame+0x20`). The old body stored the original velocity word at `frame+0x20` and reloaded it
//! after every `PATH_SelectBranch` call; since `PATH_QueueAppend` writes the first queue item at
//! `frame+0x20`, the reload sees the item's first word when a node queued an event. That alias is
//! kept on purpose: the word is stored at `frame+0x20` and reloaded there.
//! `PATH_TrackAdvance` saves and restores the 0x110-byte voice on a scratch frame of the old size
//! (`0x160`), with the old block-copy layout and the same event-check points in the copy loops.
//!
//! No floats are computed here. Not reproduced on purpose: cycle charges, register saves, and
//! stale argument registers for callees that ignore them. Kernel services: none.

use crate::abi::{arg, set_ret};
use crate::call::{gcall, Unwound};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

const PATH_REMAP_NODE: u32 = 0x003d_3c90;
const PATH_SELECT_BRANCH: u32 = 0x003d_37a0;
const PATH_QUEUE_APPEND: u32 = 0x003d_0b18;
const PATHI_COPY_EVENT: u32 = 0x003d_2068;
const PATH_ADD_EVENT_TO_MAPS: u32 = 0x003d_1f80;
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

/// Voice fields and size.
const PATH_VOICE_VEL: u32 = 0x01;
const PATH_VOICE_FLAGS: u32 = 0x20;
const PATH_VOICE_CHORD: u32 = 0x2f;
const PATH_VOICE_NODE: u32 = 0x2c;
const PATH_VOICE_CUR: u32 = 0x30;
const PATH_VOICE_CUR_NODE: u32 = 0x36;

// --- Helpers. --------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `gcall` with the callee's whole 64-bit `v0` preserved (returns the signed int or pointer as
/// the callee left it, not just the low word).
fn gcall64(c: &mut Cpu, f: u32, a: &[u32]) -> R<u64> {
    gcall(c, f, a)?;
    Ok(c.g[V0][0])
}

/// Open a scratch stack frame of `bytes` bytes below `sp`, run `f` with its base, and restore
/// `sp` on success.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let buffer = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(buffer);
    let result = f(c, buffer);
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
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

/// Copy `0x110` bytes between the voice and the saved-voice frame the way the old body does
/// (`0x100` in 0x20-byte blocks, then a 0x10 tail); the block-copy loop checks events at the
/// original heads (`head_aligned` when `aligned`, else `head_unaligned`).
fn copy_voice(
    c: &mut Cpu,
    src: u32,
    dst: u32,
    aligned: bool,
    head_aligned: u32,
    head_unaligned: u32,
) {
    let head = if aligned {
        head_aligned
    } else {
        head_unaligned
    };
    for block in 0..8u32 {
        let s = src.wrapping_add(block * 0x20);
        let d = dst.wrapping_add(block * 0x20);
        if aligned {
            let mut v = [0u64; 4];
            for (i, slot) in v.iter_mut().enumerate() {
                *slot = c.ld(s.wrapping_add(8 * i as u32));
            }
            for (i, slot) in v.iter().enumerate() {
                c.sd(d.wrapping_add(8 * i as u32), *slot);
            }
        } else {
            for (i, r) in [T0, T1, T2, T3].into_iter().enumerate() {
                let o = 8 * i as u32;
                c.ldl(r, s.wrapping_add(o + 7));
                c.ldr(r, s.wrapping_add(o));
            }
            for (i, r) in [T0, T1, T2, T3].into_iter().enumerate() {
                let o = 8 * i as u32;
                c.sdl(r, d.wrapping_add(o + 7));
                c.sdr(r, d.wrapping_add(o));
            }
        }
        if block + 1 < 8 && event_due(c) {
            deliver_event_here(c, head);
        }
    }
    let s = src.wrapping_add(0x100);
    let d = dst.wrapping_add(0x100);
    c.ldl(T2, s.wrapping_add(7));
    c.ldr(T2, s);
    c.ldl(T3, s.wrapping_add(0xf));
    c.ldr(T3, s.wrapping_add(8));
    c.sdl(T2, d.wrapping_add(7));
    c.sdr(T2, d);
    c.sdl(T3, d.wrapping_add(0xf));
    c.sdr(T3, d.wrapping_add(8));
}

// --- PATH_TrackQueueNode (0x3d3900). ---------------------------------------------------------

/// Type-0 node with an event (`w8 & 0x7c00`): clears the queue header (`frame+0x10`) and the
/// event (`frame`), fills the event from the node's event table entry, appends it, copies it and
/// adds it to the event maps.
fn ptqn_queue_node_event(c: &mut Cpu, frame: u32, e: u32) -> R<()> {
    let q = frame.wrapping_add(0x10);
    gcall(c, MEMSET, [q, 0, 0x10])?;
    gcall(c, MEMSET, [frame, 0, 0x10])?;
    let state = rd32(c, PATH_STATE_PTR);
    let w8 = rd32(c, e.wrapping_add(8));
    let event_table = rd32(c, state.wrapping_add(PATH_EVENT_TABLE));
    let entry_off = (w8 >> 8) & 0x7c;
    let t = rd32(c, event_table.wrapping_add(entry_off).wrapping_sub(4));
    let bc = if t & 0x80 != 0 { 0x64u32 } else { 0u32 };
    c.sb(frame.wrapping_add(0xc), bc as u64);
    let bit47 = ((t >> 7) & 1) as u64;
    let ev_lo = c.ld(frame.wrapping_add(8));
    c.sd(
        frame.wrapping_add(8),
        (ev_lo & 0xffff_7fff_ffff_ffff) | (bit47 << 47),
    );
    c.sh(frame.wrapping_add(0xe), 0x25a0);
    c.sb(frame.wrapping_add(9), 6);
    let q_hi = c.ld(frame.wrapping_add(0x18));
    let w8b = rd32(c, e.wrapping_add(8));
    let ev_hi = c.ld(frame.wrapping_add(8));
    let f7 = (((w8b >> 10) & 0x1f).wrapping_sub(1) & 0x7f) as u64;
    c.sw(frame, 0x1f00_0001);
    let ev_hi = (ev_hi & 0xffff_80ff_ffff_ffff) | (f7 << 40);
    c.sd(frame.wrapping_add(0x18), q_hi & 0xffff_0fff_ffff_ffff);
    c.sd(frame.wrapping_add(8), ev_hi);
    c.sb(frame.wrapping_add(8), 0xff);
    let h_e = c.lhu(frame.wrapping_add(0xe));
    let time = rd32(c, PATH_TRACK_TIME).wrapping_add(h_e as u32);
    c.sw(frame.wrapping_add(0x14), h_e);
    c.sw(frame.wrapping_add(4), time as u64);
    gcall(c, PATH_QUEUE_APPEND, [q, frame])?;
    let ev_copy = gcall(c, PATHI_COPY_EVENT, [q])?;
    let handle = rd32(c, PATH_EVENT_MAPS.wrapping_add(0x30));
    gcall(c, PATH_ADD_EVENT_TO_MAPS, [handle, ev_copy])?;
    Ok(())
}

/// `short PATH_TrackQueueNode(int track, int node, int vel)` (0x3d3900): walks the track's node
/// graph from `node` (remapped through the track, `k`), handling the control nodes (type <= 0):
/// type 0 makes the node current on its voice, queues its event (if any) and calls the node
/// callback; -1 sets the voice's repeat count once per node; -2 and type-0 nodes with the time
/// flag take the velocity from the track time; -3 adds a branch event to the event maps. Each
/// step picks the next node with `PATH_SelectBranch`; returns the first playable node (type > 0),
/// remapped.
pub fn path_track_queue_node(c: &mut Cpu, track: u32, node: u32, vel: u32) -> R<i16> {
    with_stack(c, 0xd0, |c, frame| {
        // Saved velocity word at frame+0x20 (aliases the first queued item, as the old body).
        wr32(c, frame.wrapping_add(0x20), vel);
        let mut cur_vel = vel;
        let remap = gcall(c, PATH_REMAP_NODE, [track, node])?;
        let mut k = (remap as i32 as i16) as i32;
        let state = rd32(c, PATH_STATE_PTR);
        let mut e = path_node(c, state, k);
        let voice_idx = (c.lhu(e.wrapping_add(2)) & 0x1f) as u32;
        let voice = rd32(
            c,
            state
                .wrapping_add(voice_idx.wrapping_shl(2))
                .wrapping_add(PATH_VOICES),
        );
        let mut ty = c.lh(e) as i16;

        while ty <= 0 {
            match ty {
                0 => {
                    wr32(c, voice.wrapping_add(PATH_VOICE_CUR), e);
                    if rd32(c, e.wrapping_add(8)) & 0x7c00 != 0 {
                        ptqn_queue_node_event(c, frame, e)?;
                    }
                    if rd32(c, e.wrapping_add(4)) & 0x000e_0000 == 0x0002_0000 {
                        cur_vel = path_vel_from_time(c);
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
                        let voice_node = c.lh(voice.wrapping_add(PATH_VOICE_NODE)) as i16 as i32;
                        if k != voice_node {
                            let flags = rd32(c, voice.wrapping_add(PATH_VOICE_FLAGS));
                            let count = w >> 28;
                            c.sh(voice.wrapping_add(PATH_VOICE_NODE), sx(k as u32));
                            wr32(
                                c,
                                voice.wrapping_add(PATH_VOICE_FLAGS),
                                (flags & 0xffff_fff0) | count,
                            );
                        }
                    }
                }
                -2 => {
                    cur_vel = path_vel_from_time(c);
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
                    gcall(c, PATH_ADD_EVENT_TO_MAPS, [handle, ptr])?;
                }
                _ => {}
            }

            let sel = gcall(c, PATH_SELECT_BRANCH, [k as u32, cur_vel])?;
            cur_vel = rd32(c, frame.wrapping_add(0x20));
            let remap = gcall(c, PATH_REMAP_NODE, [track, sel])?;
            k = (remap as i32 as i16) as i32;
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

        let remap = gcall(c, PATH_REMAP_NODE, [track, k as u32])?;
        Ok(remap as i32 as i16)
    })
}

// --- PATH_TrackAdvance (0x3d3d20). ------------------------------------------------------------

/// `void PATH_TrackAdvance(int voice)` (0x3d3d20): advances a voice to its next node. Saves the
/// voice (0x110 bytes on the stack) and the event write pointer; repeats the current node while
/// its repeat count allows (`wC & 2`, count <= rows * columns of w4), else selects the branch for
/// the voice's velocity and queues the path to the next playable node. A node owned by another
/// voice only posts its events (the voice stops: node -1); otherwise the voice moves there and
/// submits its queue, and a failed submit (negative, not -9999) restores the saved voice and
/// pointer.
pub fn path_track_advance(c: &mut Cpu, voice_index: u32) -> R<()> {
    with_stack(c, 0x160, |c, frame| {
        let state = rd32(c, PATH_STATE_PTR);
        let old_write = rd32(c, state.wrapping_add(PATH_EVENT_WRITE));
        let v = rd32(
            c,
            state
                .wrapping_add(voice_index.wrapping_shl(2))
                .wrapping_add(PATH_VOICES),
        );
        let aligned = (v & 7) == 0;
        copy_voice(c, v, frame, aligned, 0x003d_3dc4, 0x003d_3d6c);

        let state = rd32(c, PATH_STATE_PTR);
        let cur_node = c.lh(v.wrapping_add(PATH_VOICE_CUR_NODE)) as i16 as i64;
        let flags = rd32(c, v.wrapping_add(PATH_VOICE_FLAGS));
        let node_rec = {
            let index_table = rd32(c, state.wrapping_add(PATH_NODE_INDEX));
            let nodes = rd32(c, state.wrapping_add(PATH_NODES));
            let at = index_table.wrapping_add((cur_node as u32).wrapping_shl(1));
            let off = (c.lh(at) as i16 as i32).wrapping_shl(2) as u32;
            nodes.wrapping_add(off)
        };
        let n = (((flags.wrapping_shl(23)) as i32) >> 27) as i32;
        let chord = c.lbu(v.wrapping_add(PATH_VOICE_CHORD)) as u32;
        let mut ch: i64 = if chord != 0 { 1 } else { -1 };
        let mut sel: u64 = u64::MAX;
        let mut repeat = false;
        if n > 0 && rd32(c, node_rec.wrapping_add(0xc)) & 2 != 0 {
            let w4 = rd32(c, node_rec.wrapping_add(4));
            let cols = (w4 >> 20) & 0xf;
            let rows = (w4 >> 24) & 0xf;
            if rows.wrapping_mul(cols) >= n as u32 {
                sel = cur_node as u64;
                ch = n as i64;
                repeat = true;
            }
        }
        if !repeat {
            let cur = c.lh(v.wrapping_add(PATH_VOICE_CUR_NODE)) as i16 as i64;
            if cur >= 0 {
                let vel = c.lbu(v.wrapping_add(PATH_VOICE_VEL)) as u32;
                sel = gcall64(c, PATH_SELECT_BRANCH, &[cur as u32, vel])?;
            }
        }
        if (sel as i64) >= 0 {
            let track_id = c.lh(v.wrapping_add(PATH_VOICE_CUR_NODE)) as i16 as i32;
            let vel = c.lbu(v.wrapping_add(PATH_VOICE_VEL)) as u32;
            sel = gcall64(c, PTA_TRACK_QUEUE_NODE, &[track_id as u32, sel as u32, vel])?;
        }

        let state = rd32(c, PATH_STATE_PTR);
        let w = {
            let index_table = rd32(c, state.wrapping_add(PATH_NODE_INDEX));
            let nodes = rd32(c, state.wrapping_add(PATH_NODES));
            let at = index_table.wrapping_add((sel as u32).wrapping_shl(1));
            let off = (c.lh(at) as i16 as i32).wrapping_shl(2) as u32;
            let node_rec = nodes.wrapping_add(off);
            let slot = (c.lhu(node_rec.wrapping_add(2)) & 0x1f) as u32;
            rd32(
                c,
                state
                    .wrapping_add(PATH_VOICES)
                    .wrapping_add(slot.wrapping_shl(2)),
            )
        };
        if w != 0 && w != v {
            let flags = rd32(c, v.wrapping_add(PATH_VOICE_FLAGS));
            let new_flags = (flags & 0xffff_fe0f) | (((ch as u32) & 0x1f) << 4);
            c.sh(v.wrapping_add(PATH_VOICE_CUR_NODE), u64::MAX);
            wr32(c, v.wrapping_add(PATH_VOICE_FLAGS), new_flags);
            gcall(c, PTA_POST_NODE_EVENTS, [sel as u32])?;
            return Ok(());
        }

        let flags = rd32(c, v.wrapping_add(PATH_VOICE_FLAGS));
        let new_flags = (flags & 0xffff_fe0f) | (((ch as u32) & 0x1f) << 4);
        c.sh(v.wrapping_add(PATH_VOICE_CUR_NODE), sel);
        wr32(c, v.wrapping_add(PATH_VOICE_FLAGS), new_flags);
        let r = gcall64(c, PTA_TRACK_SUBMIT_QUEUE, &[v])?;
        if (r as i64) >= 0 {
            return Ok(());
        }
        if r != (-9999i64 as u64) {
            let state = rd32(c, PATH_STATE_PTR);
            wr32(c, state.wrapping_add(PATH_EVENT_WRITE), old_write);
            copy_voice(c, frame, v, aligned, 0x003d_3fe8, 0x003d_3f90);
        }
        Ok(())
    })
}

// --- Register adapters. ----------------------------------------------------------------------

#[allow(dead_code)]
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

#[allow(dead_code)]
fn done_short(c: &mut Cpu, ra: u64, r: R<i16>) {
    if let Ok(v) = r {
        set_ret(c, v as i16 as u32);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

#[allow(dead_code)]
fn a_path_track_queue_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_track_queue_node(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_short(c, ra, r);
}

#[allow(dead_code)]
fn a_path_track_advance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = path_track_advance(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, FAKE};
    use crate::difftest::{Rng, DATA};
    use crate::ssx3_ee;

    /// This module's gate word and magic (`target/gate/native/n20/assignments.json`).
    const GATE: u32 = DATA + 0x21e0;
    const MAGIC: u32 = 0x5e20_000f;

    const FIX: u32 = DATA + 0x1_0000;
    const RESULT: u32 = FIX;

    // Script word for the gated PATH_TrackSubmitQueue fake (sentinel = real body).
    const F_SUBMIT_ANS: u32 = FIX + 0x100;
    const SUBMIT_REAL: u32 = 0xdead_beef;

    // PATH_TrackQueueNode / PATH_TrackAdvance fixture.
    const STATE: u32 = FIX + 0x2000;
    const EVENTS: u32 = FIX + 0x4000;
    const NODES: u32 = FIX + 0x5000;
    const INDEX: u32 = FIX + 0x6000;
    const BRANCHES: u32 = FIX + 0x6800;
    const VOICES: u32 = FIX + 0x7000;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    // --- Gated fake for PATH_TrackSubmitQueue (to reach failed/busy submit). ------------------

    fn fake_003d41a8(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_003d41a8),
                ssx3_ee::s14::f_003d41a8__generated,
            );
        }
        let ans = c.bus.read32(F_SUBMIT_ANS);
        if ans == SUBMIT_REAL {
            ssx3_ee::s14::f_003d41a8__generated(c);
        } else {
            c.g[V0][0] = sx(ans);
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D41A8),
                fake_003d41a8,
                prev_cell(fake_003d41a8),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn run_void(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                c.bus.write64(RESULT, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_queue_node(c: &mut Cpu) {
        ssx3_ee::s14::f_003d3900__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_queue_node(c: &mut Cpu) {
        a_path_track_queue_node(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // --- PATH_TrackQueueNode. ------------------------------------------------------------------
    // Branches: playable start node (does not enter the loop); loop chain of control nodes of
    // every kind (type 0 with/without event, timed/untimed, callback present/absent; -1 repeat
    // nibble zero/non-zero, voice node same/different; -2 timed velocity; -3 branch event;
    // other negative type); each node picks its branch back to the next node until a playable
    // one (type > 0) is reached; final remap returns the node. Real RemapNode, SelectBranch,
    // QueueAppend, copyevent, AddEventToMaps, memset, SelectBranch; callback via FAKE miss.

    #[test]
    fn path_track_queue_node_boundary() {
        run_void(
            old_queue_node,
            new_queue_node,
            0x003d_3900,
            300,
            &|c, r, seed| {
                c.pc = 0x003d_3900;
                put32(c, PATH_STATE_PTR, STATE);
                for off in (0..0xa00u32).step_by(4) {
                    put32(c, STATE + off, 0);
                }
                put32(c, STATE + PATH_NODES, NODES);
                put32(c, STATE + PATH_NODE_INDEX, INDEX);
                put32(c, STATE + PATH_BRANCH_INDEX, BRANCHES);
                put32(c, STATE + PATH_EVENT_TABLE, EVENTS);
                for v in 0..4u32 {
                    let voice = VOICES + 0x40 * v;
                    put32(c, STATE + PATH_VOICES + 4 * v, voice);
                    put32(c, voice + PATH_VOICE_FLAGS, r.next_u32());
                    put16(c, voice + PATH_VOICE_NODE, (r.next_u32() % 4) as u16);
                }
                for i in 0..32u32 {
                    put32(c, EVENTS + 4 * i, r.next_u32());
                }
                for i in 0..8u32 {
                    put16(c, BRANCHES + 2 * i, (r.next_u32() % 8) as u16);
                }
                put32(c, PATH_TRACK_TIME, r.next_u32() % 100_000);
                let callback = if seed % 3 == 0 { 0 } else { FAKE };
                put32(c, PATH_NODE_CALLBACK, callback);
                put32(c, PATH_NODE_CALLBACK_ARG, r.next_u32());
                let last = seed % 6;
                for k in 0..8u32 {
                    put16(c, INDEX + 2 * k, (k * 8) as u16);
                    let node = NODES + 0x20 * k;
                    let ty: u16 = if k >= last {
                        1 + (r.next_u32() % 5) as u16
                    } else {
                        match r.next_u32() % 5 {
                            0 | 1 => 0,
                            2 => 0xffff,
                            3 => 0xfffe,
                            _ => {
                                if r.next_u32() % 2 == 0 {
                                    0xfffd
                                } else {
                                    0xfffc
                                }
                            }
                        }
                    };
                    put16(c, node, ty);
                    let h2 = (r.next_u32() as u16 & 0xffe0) | (r.next_u32() % 4) as u16;
                    put16(c, node + 2, h2);
                    let timed = if r.next_u32() % 2 == 0 {
                        0x20000
                    } else {
                        (r.next_u32() % 8) << 17
                    };
                    put32(c, node + 4, timed | 1 << 12 | (r.next_u32() & 0xfff0_0f00));
                    let event = if r.next_u32() % 2 == 0 {
                        0
                    } else {
                        r.next_u32() % 32
                    };
                    put32(c, node + 8, (r.next_u32() & !0x7c00) | (event << 10));
                    put32(c, node + 0xc, (r.next_u32() % 8) << 2);
                    // Catch-all branch to the next node.
                    c.bus.write8(node + 0x10, 0x80);
                    c.bus.write8(node + 0x11, 0x7f);
                    put16(c, node + 0x12, (k + 1) as u16);
                }
                c.g[A0][0] = if seed % 2 == 0 {
                    u64::MAX
                } else {
                    (r.next_u32() % 4) as u64
                };
                c.g[A1][0] = 0;
                c.g[A2][0] = (r.next_u32() % 128) as u64;
            },
        );
    }

    // --- PATH_TrackAdvance. --------------------------------------------------------------------
    // Branches: aligned/unaligned voice; current node none (-1) or 0-3; repeat count off, below
    // or within the node's rows * columns; SelectBranch to a node or to none (no branches);
    // TrackQueueNode to a playable node; target owned by another voice (PostNodeEvents) or, for
    // "none", by the voice itself / nobody / another voice; SubmitQueue real short path, or the
    // gated fake answering >= 0, -9999 (busy) and -18 (failed submit restoring voice and event
    // write pointer). For seeds 13k and 13k+1 the fixture forces cur = -1 and node -1 owned by
    // the voice so the busy/failed arms are always reached.

    #[test]
    fn path_track_advance_boundary() {
        run_void(
            ssx3_ee::s14::f_003d3d20__generated,
            a_path_track_advance,
            0x003d_3d20,
            300,
            &|c, r, seed| {
                c.pc = 0x003d_3d20;
                put32(c, PATH_STATE_PTR, STATE);
                for off in (0..0xa00u32).step_by(4) {
                    put32(c, STATE + off, 0);
                }
                put32(c, STATE, u32::MAX); // no current voice
                put32(c, STATE + PATH_NODES, NODES);
                put32(c, STATE + PATH_NODE_INDEX, INDEX);
                put32(c, STATE + PATH_EVENT_WRITE, r.next_u32());
                let voice = VOICES + 4 * (seed / 2 % 2);
                let voices = [voice, VOICES + 0x200, VOICES + 0x400, 0];
                for (i, &v) in voices.iter().enumerate() {
                    put32(c, STATE + PATH_VOICES + 4 * i as u32, v);
                }
                for off in (0..0x600u32).step_by(4) {
                    put32(c, VOICES + off, r.next_u32());
                }
                let forced_submit = matches!(seed % 13, 0 | 1);
                let cur: u16 = if forced_submit || seed % 5 == 0 {
                    0xffff
                } else {
                    (r.next_u32() % 4) as u16
                };
                put16(c, voice + PATH_VOICE_CUR_NODE, cur);
                let n = [0u32, 0x1f, 1, 2, 4, 9][(seed / 3 % 6) as usize];
                let flags = c.bus.read32(voice + PATH_VOICE_FLAGS) & !0x1f0 | n << 4;
                put32(c, voice + PATH_VOICE_FLAGS, flags);
                let chord = if r.next_u32() % 2 == 0 {
                    0
                } else {
                    1 + r.next_u32() % 255
                };
                c.bus.write8(voice + PATH_VOICE_CHORD, chord as u8);
                c.bus
                    .write8(voice + PATH_VOICE_VEL, (r.next_u32() % 128) as u8);
                for k in 0..9u32 {
                    put16(c, INDEX + 2 * k, (k * 8) as u16);
                    let node = NODES + 0x20 * k;
                    put16(c, node, 1 + (r.next_u32() % 4) as u16);
                    let slot = if k < 8 {
                        1 + r.next_u32() % 2
                    } else if forced_submit {
                        0
                    } else {
                        [0, 1, 3][(seed % 3) as usize]
                    };
                    put16(c, node + 2, (r.next_u32() as u16 & 0xffe0) | slot as u16);
                    let branches = if r.next_u32() % 4 == 0 { 0 } else { 1 };
                    put32(
                        c,
                        node + 4,
                        (r.next_u32() & 0x0ff0_0000)
                            | branches << 12
                            | (r.next_u32() & 0xf000_0f00),
                    );
                    put32(c, node + 8, r.next_u32());
                    put32(c, node + 0xc, r.next_u32());
                    c.bus.write8(node + 0x10, 0x80);
                    c.bus.write8(node + 0x11, 0x7f);
                    put16(c, node + 0x12, (r.next_u32() % 8) as u16);
                }
                // node -1 is node 8
                put16(c, INDEX - 2, 8 * 8);
                // Failed/busy submit for the forced seeds, real SubmitQueue otherwise.
                let ans = match seed % 13 {
                    0 => (-9999i32) as u32,
                    1 => (-18i32) as u32,
                    _ => SUBMIT_REAL,
                };
                put32(c, F_SUBMIT_ANS, ans);
                c.g[A0][0] = 0;
            },
        );
    }
}
