//! `bankmonitor_10` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-10`): the PATH
//! event queue helpers (remove/run items/service queue), PATH init and track memory sizing, the
//! PATH player/map selection, sorting and voice counting helpers, and the speech instance
//! constructor.
//!
//! The PATH global pointers and flags (`0x44f420` selected player, `0x44f428` release callback,
//! `0x44f42c`/`0x44f42d` init/pause bytes, `0x44f430` selected id, `0x44f438` tick,
//! `0x44f43c` debug flags), the four 0x928-byte path player records at `0x517610`, and the queue
//! states and speech instance live in guest RAM at their game addresses and layouts through the
//! named offsets below. Calls to other functions stay `gcall`s by address so the call logs match
//! the generated bodies; the release callback is called by its loaded address.
//!
//! `PATH_RemoveEvent` passes the incoming `mode` (a1) through to the release callback and reloads
//! the selected-player pointer at the same points as the old body (a callback or memcpy fake can
//! replace it). `PATH_ServiceQueue` reloads the queue header after `PATH_ExecuteAction` and
//! updates it with the old 0x0fc00000 mask. `PATH_SortMaps` uses a Rust scratch record (the old
//! stack buffer is local state) and copies every byte of the 0x928-byte records in the old
//! 0x920 + 8-byte tail order, with the event checks at the old copy-loop heads.
//! `SpeechInstance_ctor` passes all seven argument lanes (`a0`..`a3`, `t0`..`t2`) and calls
//! `StreamArray_CreateStreamDefaultParams` with the old five lanes (including `t0 = 0x20000`).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and register saves, the stale
//! argument registers for callees that ignore them, the dead 16-byte event-header copy to the
//! stack in `PATH_RemoveEvent`, and the `v0` leftovers of void functions. The `PATH_SortMaps`
//! unaligned-copy branches are unreachable with the fixed aligned record base (`0x517610`,
//! stride `0x928`); the `PATH_FindMap` out-of-range selection branch is likewise unreachable
//! from its 0..4 loop. Kernel services: none.

use crate::abi::set_ret;
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{GP, RA};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const PATH_EXECUTE_ACTION: u32 = 0x003c_fc30;

// --- Guest data and offsets. -------------------------------------------------------------------

const PATH_SELECTED_PLAYER: u32 = 0x0044_f420;
const PATH_NODE_CALLBACK: u32 = 0x0044_f428;
const PATH_INITED: u32 = 0x0044_f42c;
const PATH_PAUSE: u32 = 0x0044_f42d;
const PATH_SELECTED_ID: u32 = 0x0044_f430;
const PATH_TICK: u32 = 0x0044_f438;
const PATH_DEBUG_FLAGS: u32 = 0x0044_f43c;

const PATH_MAP_TABLE: u32 = 0x0051_7610;
const PATH_MAP_SIZE: u32 = 0x928;
const PATH_MAP_ID: u32 = 0x30;
const PATH_MAP_HDR: u32 = 0x34;
const PATH_MAP_VOICES: u32 = 0x58;
const PATH_MAP_VOICE_COUNT: u32 = 24;
const PATH_MAP_LAST_WORD: u32 = 0x924;
const PATH_RECORD_BYTES: usize = PATH_MAP_SIZE as usize;

const PATH_QUEUE_SLOTS: u32 = 0xdc;
const PATH_QUEUE_START_TIME: u32 = 0x0;
const PATH_QUEUE_STAMP: u32 = 0x8;
const PATH_QUEUE_HEADER: u32 = 0xc;
const PATH_QUEUE_ENTRY_BASE: u32 = 0x10;
const PATH_QUEUE_ENTRY_SIZE: u32 = 0x10;
const PATH_QUEUE_TIME: u32 = 0x4;
const PATH_QUEUE_FLAGS: u32 = 0x8;
const PATH_QUEUE_DUE_FLAG: u32 = 0x0400_0000;
const PATH_QUEUE_HEADER_KEEP: u32 = 0xf03f_ffff;
const PATH_QUEUE_SLOT_COUNT: u32 = 16;

const PATH_EVENT_SLOTS: u32 = 0xdc;
const PATH_EVENT_HEAP: u32 = 0x11c;
const PATH_EVENT_COUNT: u32 = 0x91c;
const PATH_EVENT_HDR_HI: u32 = 0xe;

/// `gp + 0x6c4`: the speech system (`cSpeechSys`, `audio + 0x5560`); its first word is its
/// `_vb$10cStreamSys` (`SsxAudio::SPEECH_SYS_VBASE`, read through `vbase`).
const SPEECH_STREAM_GP: u32 = 0x6c4;
const SPEECH_STREAM_TYPE: u32 = 0x20000;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, addr: u32) -> u32 {
    c.lw(addr) as u32
}

fn wr32(c: &mut Cpu, addr: u32, v: u32) {
    c.sw(addr, v as u64);
}

// --- PATH event queue. -------------------------------------------------------------------------

/// `void PATH_RemoveEvent(int idx, int mode)` (0x3d1ba8): removes pending event `idx` of the
/// selected path player, shrinking its heap copy or calling the release callback for an outside
/// pointer, then fixes the 17 slot pointers (including the word at the heap start, as the old
/// loop does), clears and shifts the 16 slots, and decrements the count at `+0x91c`.
pub fn path_remove_event(c: &mut Cpu, idx: u32, mode: u32) -> R<()> {
    let player0 = rd32(c, PATH_SELECTED_PLAYER);
    let event64 = c.lw(player0
        .wrapping_add(PATH_EVENT_SLOTS)
        .wrapping_add(idx.wrapping_shl(2)));
    let event = event64 as u32;
    let size =
        ((c.lhu(event.wrapping_add(PATH_EVENT_HDR_HI)) as u32 & 0x3f) << 4).wrapping_add(0x10);
    let heap_start = player0.wrapping_add(PATH_EVENT_HEAP);
    let heap_end = player0.wrapping_add(PATH_EVENT_COUNT);
    let heap_start64 = sx(heap_start);
    let heap_end64 = sx(heap_end);
    let in_heap = !(event64 < heap_start64) && event64 < heap_end64;

    if in_heap {
        let src_end = sx(event.wrapping_add(size));
        let len = sx(heap_end.wrapping_sub(event));
        ssx3_game_lib::memory::call_memcpy_a(c, event, src_end as u32, len as u32)?;
        let player = rd32(c, PATH_SELECTED_PLAYER);
        let mut at = sx(player.wrapping_add(PATH_EVENT_SLOTS)) as u32;
        let mut slot_index = 0u32;
        loop {
            let slot64 = c.lw(at);
            if event64 < slot64 && slot64 < heap_end64 {
                let moved = sx((slot64 as u32).wrapping_sub(size));
                c.sw(at, moved);
            }
            slot_index += 1;
            at = at.wrapping_add(4);
            if slot_index < 17 {
                if event_due(c) {
                    deliver_event_here(c, 0x003d_1c58);
                }
                continue;
            }
            break;
        }
    } else {
        let target = rd32(c, PATH_NODE_CALLBACK);
        if target != 0 {
            gcall(c, target, [event, mode])?;
        }
    }

    let player = rd32(c, PATH_SELECTED_PLAYER);
    let next_index = sx(idx.wrapping_add(1));
    let slot_off = sx(idx.wrapping_shl(2));
    let slot_addr = sx(player
        .wrapping_add(slot_off as u32)
        .wrapping_add(PATH_EVENT_SLOTS)) as u32;
    c.sw(slot_addr, 0);
    if (next_index as i64) < PATH_QUEUE_SLOT_COUNT as i64 {
        let mut s0 = next_index as u32;
        let mut at = player.wrapping_add(s0.wrapping_shl(2)).wrapping_add(0xd8);
        loop {
            let v = c.lw(at.wrapping_add(4));
            s0 = sx(s0.wrapping_add(1)) as u32;
            let more = (sx(s0) as i64) < PATH_QUEUE_SLOT_COUNT as i64;
            c.sw(at, v);
            at = at.wrapping_add(4);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003d_1cd0);
            }
        }
    }
    let last = rd32(c, PATH_SELECTED_PLAYER);
    let count = rd32(c, last.wrapping_add(PATH_EVENT_COUNT));
    wr32(
        c,
        last.wrapping_add(PATH_EVENT_COUNT),
        count.wrapping_sub(1),
    );
    Ok(())
}

/// `int PATH_ServiceQueue(int queue)` (0x3d1d28): runs the due items of the queued event in
/// queue `queue` of the selected player, marking passed items and advancing the event's 6-bit
/// current index (bits 22..27) and stamp (`+8`); stops when `PATH_ExecuteAction` returns 0 and
/// returns the number of items passed.
pub fn path_service_queue(c: &mut Cpu, queue: u32) -> R<u32> {
    let selected = rd32(c, PATH_SELECTED_PLAYER);
    let slot = selected
        .wrapping_add(queue.wrapping_shl(2))
        .wrapping_add(PATH_QUEUE_SLOTS);
    let state = rd32(c, slot);
    let header = rd32(c, state.wrapping_add(PATH_QUEUE_HEADER));
    let start = (header >> 22) & 0x3f;
    let end = (header >> 16) & 0x3f;
    let mut passed: u32 = 0;
    if start < end {
        let mut index = start;
        let mut entry = state
            .wrapping_add(PATH_QUEUE_ENTRY_BASE)
            .wrapping_add(index.wrapping_shl(4));
        loop {
            let time = rd32(c, entry.wrapping_add(PATH_QUEUE_TIME));

            let due = if time != 0 {
                let start_time = rd32(c, state.wrapping_add(PATH_QUEUE_START_TIME));
                if time < start_time {
                    let tick = rd32(c, PATH_TICK);
                    let adjusted = sx(time.wrapping_add(tick));
                    c.sw(entry.wrapping_add(PATH_QUEUE_TIME), adjusted);
                }
                let time_now = rd32(c, entry.wrapping_add(PATH_QUEUE_TIME));
                let tick = rd32(c, PATH_TICK);
                let flags = if time_now < tick {
                    let old = rd32(c, entry.wrapping_add(PATH_QUEUE_FLAGS));
                    wr32(
                        c,
                        entry.wrapping_add(PATH_QUEUE_FLAGS),
                        old | PATH_QUEUE_DUE_FLAG,
                    );
                    rd32(c, entry.wrapping_add(PATH_QUEUE_FLAGS))
                } else {
                    rd32(c, entry.wrapping_add(PATH_QUEUE_FLAGS))
                };
                (flags & PATH_QUEUE_DUE_FLAG) != 0
            } else {
                let flags = rd32(c, entry.wrapping_add(PATH_QUEUE_FLAGS));
                (flags & PATH_QUEUE_DUE_FLAG) != 0
            };
            if !due {
                let result = gcall(c, PATH_EXECUTE_ACTION, [state, entry])?;
                if result == 0 {
                    return Ok(passed);
                }
            }
            let h = rd32(c, state.wrapping_add(PATH_QUEUE_HEADER));
            index = sx(index.wrapping_add(1)) as u32;
            let tick = rd32(c, PATH_TICK);
            passed = sx(passed.wrapping_add(1)) as u32;
            let current = (h >> 22) & 0x3f;
            let next_current = current.wrapping_add(1) & 0x3f;
            let new_header = (h & PATH_QUEUE_HEADER_KEEP) | (next_current << 22);
            entry = entry.wrapping_add(PATH_QUEUE_ENTRY_SIZE);
            c.sw(state.wrapping_add(PATH_QUEUE_STAMP), tick as u64);
            let new_end = (new_header >> 16) & 0x3f;
            let more = index < new_end;
            c.sw(state.wrapping_add(PATH_QUEUE_HEADER), new_header as u64);
            if more {
                if event_due(c) {
                    deliver_event_here(c, 0x003d_1da0);
                }
                continue;
            }
            break;
        }
    }
    Ok(passed)
}

// --- PATH init / map helpers. ------------------------------------------------------------------

/// `int PATH_Init(void)` (0x3d2290): returns -18 while a selection is active; otherwise clears
/// the in-use flag (`+0x34`), last word (`+0x924`) and 24 voice pointers (`+0x58`) of all four
/// path records, sets the init flag and debug flags (`0x100`), and clears the selected player
/// and pause byte. Returns 0.
pub fn path_init(c: &mut Cpu) -> i32 {
    if rd32(c, PATH_SELECTED_ID) != 0 {
        return -18;
    }
    for i in 0..4u32 {
        let base = PATH_MAP_TABLE.wrapping_add(i.wrapping_mul(PATH_MAP_SIZE));
        c.sw(base.wrapping_add(PATH_MAP_HDR), 0);
        c.sw(base.wrapping_add(PATH_MAP_LAST_WORD), 0);
        let mut at = base
            .wrapping_add(PATH_MAP_VOICES)
            .wrapping_add((PATH_MAP_VOICE_COUNT - 1) * 4);
        let mut remaining: i32 = (PATH_MAP_VOICE_COUNT - 1) as i32;
        loop {
            c.sw(at, 0);
            remaining = remaining.wrapping_sub(1);
            at = at.wrapping_sub(4);
            if remaining >= 0 {
                if event_due(c) {
                    deliver_event_here(c, 0x003d_22f0);
                }
                continue;
            }
            break;
        }
        if i + 1 < 4 && event_due(c) {
            deliver_event_here(c, 0x003d_22c8);
        }
    }
    c.sb(PATH_INITED, 1);
    wr32(c, PATH_DEBUG_FLAGS, 0x100);
    c.sw(PATH_SELECTED_PLAYER, 0);
    c.sb(PATH_PAUSE, 0);
    0
}

/// `int PATH_CalcTrackMemSize(int n, int maxChunks)` (0x3d3058): the player size from
/// `pathxSND_getPlayerSize(n, maxChunks)` plus 272 plus 16 per track, rounded up to a multiple
/// of 16 by the old signed-division bias and plus 16.
pub fn path_calc_track_mem_size(c: &mut Cpu, n: u32, max_chunks: u32) -> R<u32> {
    let size = crate::bankmonitor::call_path_plat_calc_track_mem_size(c, n, max_chunks)?;
    let a0 = sx(size.wrapping_add(0x110).wrapping_add(n.wrapping_shl(4)));
    let mut v0 = sx((a0 as u32).wrapping_add(0x0f));
    if (-1i64) < (a0 as i64) {
        v0 = a0;
    }
    let q = ((v0 as u32) as i32) >> 4;
    let rounded = (q as u32).wrapping_shl(4);
    Ok(rounded.wrapping_add(0x10))
}

/// `int PATH_FindMap(unsigned id)` (0x3d4bb0): selects the first of the four path records that
/// is loaded (`+0x34` nonzero) and whose id (`+0x30`) equals `id`; writes the record to the
/// selected-player global and the id to the selected-id global (setting it to -1 first when it
/// was 0) and returns the id, or 0 when no record matches.
pub fn path_find_map(c: &mut Cpu, id: u64) -> u32 {
    for i in 0..4u32 {
        let base = PATH_MAP_TABLE.wrapping_add(i.wrapping_mul(PATH_MAP_SIZE));
        let hdr = c.lw(base.wrapping_add(PATH_MAP_HDR));
        let key = c.lw(base.wrapping_add(PATH_MAP_ID));
        if hdr != 0 && key == id {
            if c.lw(PATH_SELECTED_ID) == 0 {
                c.sw(PATH_SELECTED_ID, 0xffff_ffff);
            }
            let base64 = sx(base);
            c.sw(PATH_SELECTED_PLAYER, base64);
            c.sw(PATH_SELECTED_ID, key);
            return key as u32;
        }
        if i + 1 < 4 && event_due(c) {
            deliver_event_here(c, 0x003d_4bd8);
        }
    }
    0
}

// --- PATH_SortMaps copy helpers. ---------------------------------------------------------------

fn copy_guest_to_scratch(c: &mut Cpu, src: u32, head: u32) -> [u8; PATH_RECORD_BYTES] {
    let mut buf = [0u8; PATH_RECORD_BYTES];
    let end = src.wrapping_add(0x920);
    let mut s = src;
    let mut index = 0usize;
    while s != end {
        for k in 0..4usize {
            let v = Addr(s.wrapping_add((8 * k) as u32)).read_u64_unaligned(c);
            buf[index + 8 * k..index + 8 * k + 8].copy_from_slice(&v.to_le_bytes());
        }
        s = s.wrapping_add(0x20);
        index += 0x20;
        if s != end && event_due(c) {
            deliver_event_here(c, head);
        }
    }
    let v = Addr(s).read_u64_unaligned(c);
    buf[index..index + 8].copy_from_slice(&v.to_le_bytes());
    buf
}

fn copy_guest_chunked(c: &mut Cpu, src: u32, dst: u32, head: u32) {
    let end = src.wrapping_add(0x920);
    let mut s = src;
    let mut d = dst;
    while s != end {
        for k in 0..4u32 {
            let v = Addr(s.wrapping_add(8 * k)).read_u64_unaligned(c);
            Addr(d.wrapping_add(8 * k)).write_u64_unaligned(c, v);
        }
        s = s.wrapping_add(0x20);
        d = d.wrapping_add(0x20);
        if s != end && event_due(c) {
            deliver_event_here(c, head);
        }
    }
    let v = Addr(s).read_u64_unaligned(c);
    Addr(d).write_u64_unaligned(c, v);
}

fn copy_scratch_to_guest(c: &mut Cpu, src: &[u8; PATH_RECORD_BYTES], dst: u32, head: u32) {
    let end = dst.wrapping_add(0x920);
    let mut d = dst;
    let mut index = 0usize;
    while d != end {
        for k in 0..4usize {
            let mut bytes = [0u8; 8];
            bytes.copy_from_slice(&src[index + 8 * k..index + 8 * k + 8]);
            let v = u64::from_le_bytes(bytes);
            Addr(d.wrapping_add((8 * k) as u32)).write_u64_unaligned(c, v);
        }
        d = d.wrapping_add(0x20);
        index += 0x20;
        if d != end && event_due(c) {
            deliver_event_here(c, head);
        }
    }
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&src[index..index + 8]);
    let v = u64::from_le_bytes(bytes);
    Addr(d).write_u64_unaligned(c, v);
}

/// `void PATH_SortMaps(void)` (0x3d4c40): sorts the four path records in use (`+0x34` nonzero)
/// by their id (`+0x30`, unsigned) with the old selection-style swap loop, swapping complete
/// 0x928-byte records (i -> scratch, j -> i, scratch -> j).
pub fn path_sort_maps(c: &mut Cpu) {
    for i in 0..4u32 {
        let base_i = PATH_MAP_TABLE.wrapping_add(i.wrapping_mul(PATH_MAP_SIZE));
        let hdr_i = c.lw(base_i.wrapping_add(PATH_MAP_HDR));
        if hdr_i != 0 && i + 1 < 4 {
            let mut j = i + 1;
            loop {
                let base_j = PATH_MAP_TABLE.wrapping_add(j.wrapping_mul(PATH_MAP_SIZE));
                let hdr_j = c.lw(base_j.wrapping_add(PATH_MAP_HDR));
                if hdr_j != 0 {
                    let key_j = c.lw(base_j.wrapping_add(PATH_MAP_ID));
                    let key_i = c.lw(base_i.wrapping_add(PATH_MAP_ID));
                    if (key_j as u32) < (key_i as u32) {
                        let head1 = if base_i & 7 == 0 {
                            0x003d_4d48
                        } else {
                            0x003d_4cec
                        };
                        let scratch = copy_guest_to_scratch(c, base_i, head1);
                        let head2 = if (base_j | base_i) & 7 == 0 {
                            0x003d_4df4
                        } else {
                            0x003d_4da0
                        };
                        copy_guest_chunked(c, base_j, base_i, head2);
                        let head3 = if base_j & 7 == 0 {
                            0x003d_4e98
                        } else {
                            0x003d_4e44
                        };
                        copy_scratch_to_guest(c, &scratch, base_j, head3);
                    }
                }
                j += 1;
                if j < 4 {
                    if event_due(c) {
                        deliver_event_here(c, 0x003d_4ca8);
                    }
                    continue;
                }
                break;
            }
        }
        if i + 1 < 4 && event_due(c) {
            deliver_event_here(c, 0x003d_4c70);
        }
    }
}

/// `int PATH_CountTracks(unsigned mask)` (0x3d5330): counts the nonzero voice pointers (`+0x58`,
/// 24 slots) of each loaded path record (`+0x34` nonzero) whose group bit `1<<24+i` is set in
/// `mask`.
pub fn path_count_tracks(c: &mut Cpu, mask: u32) -> u32 {
    let mut count: u32 = 0;
    for i in 0..4u32 {
        let bit = 0x0100_0000u32 << i;
        if (mask & bit) != 0 {
            let base = PATH_MAP_TABLE.wrapping_add(i.wrapping_mul(PATH_MAP_SIZE));
            if c.lw(base.wrapping_add(PATH_MAP_HDR)) != 0 {
                let mut at = base.wrapping_add(PATH_MAP_VOICES);
                let mut remaining: i32 = (PATH_MAP_VOICE_COUNT - 1) as i32;
                loop {
                    let v = c.lw(at);
                    let next_count = sx(count.wrapping_add(1));
                    at = at.wrapping_add(4);
                    remaining = remaining.wrapping_sub(1);
                    let more = remaining >= 0;
                    if v != 0 {
                        count = next_count as u32;
                    }
                    if more {
                        if event_due(c) {
                            deliver_event_here(c, 0x003d_5380);
                        }
                        continue;
                    }
                    break;
                }
            }
        }
        if i + 1 < 4 && event_due(c) {
            deliver_event_here(c, 0x003d_5358);
        }
    }
    count
}

// --- Speech instance constructor. --------------------------------------------------------------

/// `cSpeechInstance* cSpeechInstance::cSpeechInstance(this, instanceIndex, streamId, section,
/// memType, loadLangHead, reserved)` (0x002afa68): fills the instance header, clears the four
/// event-file pairs and fields, creates the speech stream and reads its speech.inf section.
/// Returns `this`.
pub fn speech_instance_ctor(
    c: &mut Cpu,
    this: u32,
    instance_index: u32,
    stream_id: u32,
    section: u32,
    mem_type: u32,
    load_lang_head: u32,
    reserved: u32,
) -> R<u32> {
    c.sw(this.wrapping_add(4), stream_id as u64);
    c.sw(this.wrapping_add(0x900), 1);
    c.sw(this.wrapping_add(8), reserved as u64);
    c.sw(this, instance_index as u64);
    c.sw(this.wrapping_add(0xec), 0);
    c.sw(this.wrapping_add(0xf0), 0);
    c.sw(this.wrapping_add(0x8c4), 0);
    c.sw(this.wrapping_add(0x8c8), 0);
    c.sw(this.wrapping_add(0x8cc), 0);
    c.sw(this.wrapping_add(0x8d0), 0);
    c.sw(this.wrapping_add(0x8f4), 0);
    c.sb(this.wrapping_add(0xc), 0);
    for pair in 0..4u32 {
        let at = this.wrapping_add(0xcc + 8 * pair);
        c.sw(at, 0);
        c.sw(at.wrapping_add(4), 0);
    }
    // The speech system's `_vb$10cStreamSys` (`audio + 0x5560`) names the stream system.
    let gp = c.g[GP][0] as u32;
    let speech = rd32(c, gp.wrapping_add(SPEECH_STREAM_GP));
    let sys = vbase(c, speech);
    let stream_arg = rd32(c, this.wrapping_add(4));
    crate::streamsys_3::call_stream_array_create_stream_default_params(
        c,
        sys,
        stream_arg,
        mem_type,
        0,
        SPEECH_STREAM_TYPE,
    )?;
    crate::speech_config::call_load_speech_inf(c, this, instance_index, section, load_lang_head)?;
    Ok(this)
}

// --- Register adapters. ------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_value(c: &mut Cpu, ra: u64, v: u32) {
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_path_remove_event(c: &mut Cpu) {
    adapt(c, e_path_remove_event)
}

fn e_path_remove_event(c: &mut Cpu, a: &Args) -> Done {
    path_remove_event(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_path_service_queue(c: &mut Cpu) {
    adapt(c, e_path_service_queue)
}

fn e_path_service_queue(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_service_queue(c, a.w(0))?))
}

fn a_path_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = path_init(c) as u32;
    done_value(c, ra, v);
}

fn a_path_calc_track_mem_size(c: &mut Cpu) {
    adapt(c, e_path_calc_track_mem_size)
}

fn e_path_calc_track_mem_size(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(path_calc_track_mem_size(c, a.w(0), a.w(1))?))
}

fn a_path_find_map(c: &mut Cpu) {
    adapt(c, e_path_find_map)
}

fn e_path_find_map(c: &mut Cpu, a: &Args) -> Done {
    let arg0 = a.d(0);
    Ok(Out::word(path_find_map(c, arg0)))
}

fn a_path_sort_maps(c: &mut Cpu) {
    adapt(c, e_path_sort_maps)
}

fn e_path_sort_maps(c: &mut Cpu, _: &Args) -> Done {
    path_sort_maps(c);
    Ok(Out::VOID)
}

fn a_path_count_tracks(c: &mut Cpu) {
    adapt(c, e_path_count_tracks)
}

fn e_path_count_tracks(c: &mut Cpu, a: &Args) -> Done {
    let arg0 = a.w(0);
    Ok(Out::word(path_count_tracks(c, arg0)))
}

fn a_speech_instance_ctor(c: &mut Cpu) {
    adapt(c, e_speech_instance_ctor)
}

fn e_speech_instance_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(speech_instance_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
        a.w(5),
        a.w(6),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// SpeechInstance_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_speech_instance_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
    x6: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002afa68;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_speech_instance_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5, x6]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, x5 as u64, x6 as u64, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::T2][0] = ssx3_ee_rt::cpu::sx(x6);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = speech_instance_ctor(c, x0, x1, x2, x3, x4, x5, x6);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_RemoveEvent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_remove_event(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d1ba8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_remove_event)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let r = path_remove_event(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_ServiceQueue called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_service_queue(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d1d28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_service_queue)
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
        let r = path_service_queue(c, x0);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_FindMap called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_find_map(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d4bb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_find_map)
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
        let arg0 = ssx3_ee_rt::cpu::sx(x0);
        let v = path_find_map(c, arg0);
        set_ret(c, v);
        c.pc = c.g[RA][0] as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_SortMaps called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_sort_maps(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d4c40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_sort_maps)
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
        path_sort_maps(c);
        c.pc = c.g[RA][0] as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_CountTracks called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_count_tracks(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d5330;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_count_tracks)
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
        let arg0 = x0;
        let v = path_count_tracks(c, arg0);
        set_ret(c, v);
        c.pc = c.g[RA][0] as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003d_1ba8, a_path_remove_event, "PATH_RemoveEvent"),
    (0x003d_1d28, a_path_service_queue, "PATH_ServiceQueue"),
    (0x003d_2290, a_path_init, "PATH_Init"),
    (
        0x003d_3058,
        a_path_calc_track_mem_size,
        "PATH_CalcTrackMemSize",
    ),
    (0x003d_4bb0, a_path_find_map, "PATH_FindMap"),
    (0x003d_4c40, a_path_sort_maps, "PATH_SortMaps"),
    (0x003d_5330, a_path_count_tracks, "PATH_CountTracks"),
    (0x002a_fa68, a_speech_instance_ctor, "SpeechInstance_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv`).
    const GATE: u32 = DATA + 0x2220;
    const MAGIC: u32 = 0x5e20_0013;

    const FIX: u32 = DATA + 0x1_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;

    const CFG_MEMCPY_MUTATE: u32 = CFG + 0x00;
    const CFG_MEMCPY_PLAYER: u32 = CFG + 0x04;
    const CFG_ACTION_COUNTER: u32 = CFG + 0x08;
    const CFG_ACTION_MUTATE: u32 = CFG + 0x0c;
    const CFG_ACTION_HEADER: u32 = CFG + 0x10;
    const CFG_ACTION_SCRIPT: u32 = CFG + 0x20;
    const CFG_ANS_SIZE: u32 = CFG + 0x60;
    const CFG_REC_T0: u32 = CFG + 0x68;

    const PLAYER_A: u32 = FIX + 0x2000;
    const PLAYER_B: u32 = FIX + 0x4000;
    const STATE_BASE: u32 = FIX + 0x3000;
    const SELECTED_BASE: u32 = FIX + 0x5000;
    const STREAM_SYS: u32 = FIX + 0x6000;
    const STREAM_ARRAY: u32 = FIX + 0x6100;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        const R: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
        for (i, r) in R.iter().enumerate() {
            c.g[*r][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated {
        ($name:ident, $module:ident, $slot:ident, $gen:ident, |$c:ident| $body:expr) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c);
                }
                $body
            }
        };
    }

    gated!(
        fake_0041605c,
        s15,
        OVERRIDE_0041605C,
        f_0041605c__generated,
        |c| {
            if c.bus.read32(CFG_MEMCPY_MUTATE) != 0 {
                let player = c.bus.read32(CFG_MEMCPY_PLAYER);
                c.bus.write32(PATH_SELECTED_PLAYER, player);
            }
            answer(c, 0)
        }
    );

    gated!(
        fake_003cfc30,
        s14,
        OVERRIDE_003CFC30,
        f_003cfc30__generated,
        |c| {
            let state = c.g[A0][0] as u32;
            let n = c.bus.read32(CFG_ACTION_COUNTER);
            if c.bus.read32(CFG_ACTION_MUTATE) != 0 && n == 0 {
                let header = c.bus.read32(CFG_ACTION_HEADER);
                if state != 0 {
                    c.bus.write32(state + PATH_QUEUE_HEADER, header);
                }
            }
            c.bus.write32(CFG_ACTION_COUNTER, n.wrapping_add(1));
            let v = c.bus.read32(CFG_ACTION_SCRIPT + 4 * (n & 7));
            answer(c, v)
        }
    );

    gated!(
        fake_002ae478,
        s08,
        OVERRIDE_002AE478,
        f_002ae478__generated,
        |c| {
            let v = c.bus.read32(CFG_ANS_SIZE);
            answer(c, v)
        }
    );

    gated!(
        fake_002aa910,
        s08,
        OVERRIDE_002AA910,
        f_002aa910__generated,
        |c| {
            c.bus.write64(CFG_REC_T0, c.g[T0][0]);
            answer(c, 0)
        }
    );

    gated!(
        fake_002b0088,
        s08,
        OVERRIDE_002B0088,
        f_002b0088__generated,
        |c| answer(c, 0)
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0041_605c, fake_0041605c);
            hook(0x003c_fc30, fake_003cfc30);
            hook(0x002a_e478, fake_002ae478);
            hook(0x002a_a910, fake_002aa910);
            hook(0x002b_0088, fake_002b0088);
        });
        c.bus.write32(GATE, MAGIC);
    }

    const SEEDS: u32 = 64;

    fn run_calls(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            arm(c);
            c.bus.write64(RESULT, 0);
            fix(c, &mut r, seed);
        });
    }

    fn run_leaf(typed: fn(&mut Cpu), fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
                c.pc = c.g[RA][0] as u32;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                c.bus.write64(RESULT, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! v0_pair {
        ($new:ident, $newf:path) => {
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- PATH_RemoveEvent. ---------------------------------------------------------------------
    // Branches: heap event (memcpy call; event == heap start, middle) and non-heap (below heap
    // start and at/above heap end); callback absent and present; heap slot fix-up for slots
    // below/equal/inside/at end/above the event; 17-slot loop; shift loop for idx < 15 and the
    // skip for idx = 15; selected-player reloads (memcpy fake swaps the selected player).

    #[test]
    fn path_remove_event_boundary() {
        run_calls(a_path_remove_event, 0x003d_1ba8, SEEDS, &|c, r, seed| {
            let player_a = PLAYER_A;
            let player_b = PLAYER_B;
            fill(c, r, FIX + 0x1000, 0x10);
            fill(c, r, FIX + 0x5000, 0x10);
            fill(c, r, player_a, 0x940 / 4);
            fill(c, r, player_b, 0x940 / 4);
            put32(c, PATH_SELECTED_PLAYER, player_a);
            let case = seed % 5;
            let event = match case {
                0 | 1 => {
                    let offset = ((seed * 0x40) % 0x3d0) & !0xf;
                    player_a + PATH_EVENT_HEAP + offset
                }
                2 => FIX + 0x1000,
                3 => player_a + 0x920,
                _ => FIX + 0x5000,
            };
            let callback = if matches!(case, 2 | 3) { FAKE } else { 0 };
            put32(c, PATH_NODE_CALLBACK, callback);
            let idx = if seed % 7 == 0 {
                15
            } else {
                (seed % 15) as u32
            };
            let heap_end = player_a + PATH_EVENT_COUNT;
            for i in 0..16u32 {
                let v = if i == idx {
                    event
                } else {
                    match (seed + i) % 6 {
                        0 => event,
                        1 => event.wrapping_sub(4),
                        2 => event.wrapping_add(0x20),
                        3 => heap_end,
                        4 => heap_end.wrapping_add(4),
                        _ => [player_a + PATH_EVENT_HEAP, FIX + 0x1000, 0, event]
                            [((seed + i) % 4) as usize],
                    }
                };
                put32(c, player_a + PATH_EVENT_SLOTS + 4 * i, v);
            }
            put16(c, event + PATH_EVENT_HDR_HI, ((seed * 7) & 0x3f) as u16);
            put32(c, CFG_MEMCPY_MUTATE, if case == 1 { 1 } else { 0 });
            put32(c, CFG_MEMCPY_PLAYER, player_b);
            let mode = [0u32, 1, 2, 3, 0xffff_ffff][(seed % 5) as usize];
            args(c, &[idx, mode]);
        });
    }

    // --- PATH_ServiceQueue. --------------------------------------------------------------------
    // Branches: start >= end (empty); entry with zero time; entry time < event start (adds the
    // tick) and >= start; time after adjust before/after tick (due bit set or preserved); due
    // flag already set (action skipped) and clear (action called); action returns 0 (stop) and
    // nonzero (advance); header reloaded after the action and updated; loop ends at the new end.

    #[test]
    fn path_service_queue_boundary() {
        v0_pair!(new_path_service_queue, a_path_service_queue);
        run_calls(new_path_service_queue, 0x003d_1d28, SEEDS, &|c, r, seed| {
            fill(c, r, SELECTED_BASE, 0x120 / 4);
            fill(c, r, STATE_BASE, 0x400 / 4);
            put32(c, PATH_SELECTED_PLAYER, SELECTED_BASE);
            for q in 0..4u32 {
                put32(
                    c,
                    SELECTED_BASE + PATH_EVENT_SLOTS + 4 * q,
                    STATE_BASE + q * 0x100,
                );
            }
            let queue = seed % 4;
            let state = STATE_BASE + queue * 0x100;
            let empty = seed % 4 == 0;
            let start = (seed % 3) as u32;
            let count = if empty {
                start
            } else {
                let extra = 1 + ((seed / 3) % 4);
                (start + extra).min(6)
            };
            let end = if count <= start { start } else { count };
            let header = (start << 22)
                | (end << 16)
                | (r.next_u32() & 0x0000_ffff)
                | (r.next_u32() & 0xf000_0000);
            put32(c, state + PATH_QUEUE_HEADER, header);
            let start_time = match seed % 4 {
                0 => 0u32,
                1 => 0x100,
                2 => 0x8000_0100,
                _ => r.next_u32() & 0x0fff_ffff,
            };
            put32(c, state + PATH_QUEUE_START_TIME, start_time);
            put32(c, state + PATH_QUEUE_STAMP, r.next_u32());
            let tick = match seed % 6 {
                0 => 0u32,
                1 => 1,
                2 => 5,
                3 => 0x100,
                4 => 0x8000_0000,
                _ => r.next_u32(),
            };
            put32(c, PATH_TICK, tick);
            for i in 0..6u32 {
                let e = state + PATH_QUEUE_ENTRY_BASE + 16 * i;
                let mut flags = r.next_u32() & !PATH_QUEUE_DUE_FLAG;
                if i == start && !empty {
                    // Make the first item not due and unskipped so the action is called.
                    let t = if start_time == 0 {
                        tick.wrapping_add(1)
                    } else {
                        start_time.max(tick)
                    };
                    put32(c, e + PATH_QUEUE_TIME, t);
                    put32(c, e + PATH_QUEUE_FLAGS, flags);
                    continue;
                }
                let time = match (seed + i) % 6 {
                    0 => 0,
                    1 => start_time.wrapping_sub(1),
                    2 => start_time,
                    3 => tick.wrapping_sub(1),
                    4 => tick.wrapping_add(1),
                    _ => r.next_u32() & 0x0fff_ffff,
                };
                if (seed / 2 + i) % 4 == 1 {
                    flags |= PATH_QUEUE_DUE_FLAG;
                }
                put32(c, e + PATH_QUEUE_TIME, time);
                put32(c, e + PATH_QUEUE_FLAGS, flags);
            }
            for k in 0..8u32 {
                let v = match seed % 4 {
                    0 => 1u32,
                    1 => {
                        if k == 0 {
                            0
                        } else {
                            1
                        }
                    }
                    2 => {
                        if k < 2 {
                            1
                        } else {
                            0
                        }
                    }
                    _ => (r.next_u32() & 1) as u32,
                };
                put32(c, CFG_ACTION_SCRIPT + 4 * k, v);
            }
            put32(c, CFG_ACTION_COUNTER, 0);
            if seed % 5 == 0 {
                put32(c, CFG_ACTION_MUTATE, 1);
                let new_start = (seed / 5) % 2;
                let new_end = (new_start + 1 + (end % 3)).min(6);
                let new_header = (new_start << 22)
                    | (new_end << 16)
                    | (header & 0x0000_f0ff)
                    | (r.next_u32() & 0xf000_0000);
                put32(c, CFG_ACTION_HEADER, new_header);
            } else {
                put32(c, CFG_ACTION_MUTATE, 0);
            }
            args(c, &[queue]);
        });
    }

    // --- PATH_Init. ----------------------------------------------------------------------------
    // Branches: selection active (-18, no writes); otherwise all four records cleared at
    // +0x34/+0x924/+0x58..0xb4 and the four global flags set.

    #[test]
    fn path_init_boundary() {
        v0_pair!(new_path_init, a_path_init);
        run_leaf(new_path_init, &|c, r, seed| {
            c.pc = 0x003d_2290;
            put32(
                c,
                PATH_SELECTED_ID,
                if seed % 3 == 0 { 0 } else { r.next_u32() | 1 },
            );
            c.bus.write8(PATH_INITED, r.next_u32() as u8);
            c.bus.write8(PATH_PAUSE, r.next_u32() as u8);
            put32(c, PATH_DEBUG_FLAGS, r.next_u32());
            put32(c, PATH_SELECTED_PLAYER, r.next_u32());
            for i in 0..4u32 {
                let base = PATH_MAP_TABLE + i * PATH_MAP_SIZE;
                fill(c, r, base, PATH_MAP_SIZE / 4);
            }
        });
    }

    // --- PATH_CalcTrackMemSize. ----------------------------------------------------------------
    // Branches: player size positive and negative, n shifted left 4 with wrapping, the
    // signed-rounding bias for negative sizes, all low-nibble rounding and the trailing +0x10.

    #[test]
    fn path_calc_track_mem_size_boundary() {
        v0_pair!(new_path_calc, a_path_calc_track_mem_size);
        run_calls(new_path_calc, 0x003d_3058, SEEDS, &|c, r, seed| {
            let n = [
                0u32,
                1,
                0x10,
                0x1000,
                0xffff_ffff,
                0x8000_0000,
                0x7fff_fff0,
                r.next_u32(),
            ][(seed % 8) as usize];
            let max_chunks = [
                0u32,
                1,
                2,
                0x10,
                0xffff_ffff,
                0x8000_0000,
                r.next_u32(),
                r.next_u32() | 1,
            ][(seed % 8) as usize];
            let ans = match seed % 8 {
                0 => 0,
                1 => 0xffff_ff00,
                2 => 0x7fff_ffff,
                3 => 0xffff_ffff,
                4 => 0u32.wrapping_sub(0x110).wrapping_sub(n.wrapping_shl(4)),
                5 => 0u32.wrapping_sub(0x111).wrapping_sub(n.wrapping_shl(4)),
                _ => r.next_u32(),
            };
            put32(c, CFG_ANS_SIZE, ans);
            args(c, &[n, max_chunks]);
        });
    }

    // --- PATH_FindMap. -------------------------------------------------------------------------
    // Branches: no record matches; record with loaded flag 0 skipped; match with the selected-id
    // global 0 (writes -1 first) and nonzero; match at record 0..3; loaded 0 before a later
    // matching loaded record.

    #[test]
    fn path_find_map_boundary() {
        v0_pair!(new_path_find_map, a_path_find_map);
        run_leaf(new_path_find_map, &|c, r, seed| {
            c.pc = 0x003d_4bb0;
            for i in 0..4u32 {
                let base = PATH_MAP_TABLE + i * PATH_MAP_SIZE;
                fill(c, r, base, PATH_MAP_SIZE / 4);
            }
            let case = seed % 5;
            let id = match case {
                0 => 0x1122_3344,
                3 => 0x5566_7788,
                _ => r.next_u32(),
            };
            for i in 0..4u32 {
                let base = PATH_MAP_TABLE + i * PATH_MAP_SIZE;
                let (key, hdr) = match case {
                    0 => (id.wrapping_add(i + 1), r.next_u32() | 1),
                    1 | 2 => {
                        if i == (seed / 5) % 4 {
                            (id, 1 + (r.next_u32() & 0xff))
                        } else if i == ((seed / 5 + 1) % 4) {
                            (id, 0)
                        } else {
                            (id.wrapping_add(1 + i), r.next_u32() | 1)
                        }
                    }
                    3 => {
                        if i < 2 {
                            (id, 0)
                        } else if i == 2 {
                            (id, 3)
                        } else {
                            (id.wrapping_add(9), 1)
                        }
                    }
                    _ => (id, 0),
                };
                put32(c, base + PATH_MAP_ID, key);
                put32(c, base + PATH_MAP_HDR, hdr);
            }
            put32(
                c,
                PATH_SELECTED_ID,
                if case == 2 { r.next_u32() | 1 } else { 0 },
            );
            put32(c, PATH_SELECTED_PLAYER, r.next_u32());
            args(c, &[id]);
        });
    }

    // --- PATH_SortMaps. ------------------------------------------------------------------------
    // Branches: unused records skipped; ascending/no-swap, descending/all-swap, duplicate keys,
    // unsigned keys with the high bit set and mixed loaded flags; every swap copies complete
    // records. The unaligned copy branches are unreachable from the aligned fixed record base.

    #[test]
    fn path_sort_maps_boundary() {
        run_leaf(a_path_sort_maps, &|c, r, seed| {
            c.pc = 0x003d_4c40;
            for i in 0..4u32 {
                let base = PATH_MAP_TABLE + i * PATH_MAP_SIZE;
                fill(c, r, base, PATH_MAP_SIZE / 4);
            }
            let variant = seed % 6;
            let keys = match variant {
                0 => [0x8000_0000u32, 0x7fff_ffff, 0xffff_ffff, 0],
                1 => [1, 2, 3, 4],
                2 => [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()],
                3 => [0xffff_ffff, 0x8000_0000, 0x7fff_ffff, 0],
                4 => [5, 5, 5, 5],
                _ => [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()],
            };
            for i in 0..4u32 {
                let base = PATH_MAP_TABLE + i * PATH_MAP_SIZE;
                put32(c, base + PATH_MAP_ID, keys[i as usize]);
                let hdr = match variant {
                    2 => 0,
                    4 => r.next_u32() | 1,
                    _ => {
                        if (seed / 6 + i) % 4 == 0 {
                            0
                        } else {
                            r.next_u32() | 1
                        }
                    }
                };
                put32(c, base + PATH_MAP_HDR, hdr);
            }
        });
    }

    // --- PATH_CountTracks. ---------------------------------------------------------------------
    // Branches: mask bit unset for a record; record loaded flag 0; voice slot zero/nonzero;
    // all 24 slots scanned (inner loop back-edge) and each outer record selected.

    #[test]
    fn path_count_tracks_boundary() {
        v0_pair!(new_path_count_tracks, a_path_count_tracks);
        run_leaf(new_path_count_tracks, &|c, r, seed| {
            c.pc = 0x003d_5330;
            for i in 0..4u32 {
                let base = PATH_MAP_TABLE + i * PATH_MAP_SIZE;
                fill(c, r, base, PATH_MAP_SIZE / 4);
            }
            let variant = seed % 6;
            for i in 0..4u32 {
                let base = PATH_MAP_TABLE + i * PATH_MAP_SIZE;
                let hdr = match variant {
                    0 => 0,
                    5 => {
                        if (seed + i) % 3 == 0 {
                            0
                        } else {
                            r.next_u32() | 1
                        }
                    }
                    _ => r.next_u32() | 1,
                };
                put32(c, base + PATH_MAP_HDR, hdr);
                for j in 0..24u32 {
                    let v = match variant {
                        0 | 1 => 0,
                        2 => 1 + r.next_u32(),
                        3 => {
                            if j % 2 == 0 {
                                1 + r.next_u32()
                            } else {
                                0
                            }
                        }
                        _ => {
                            if r.next_u32() % 3 == 0 {
                                0
                            } else {
                                1 + r.next_u32()
                            }
                        }
                    };
                    put32(c, base + PATH_MAP_VOICES + 4 * j, v);
                }
            }
            let mask = match seed % 8 {
                0 => 0,
                1 => 0x0100_0000 << (seed % 4),
                2 => 0x0300_0000,
                3 => 0x0f00_0000,
                4 => 0xffff_ffff,
                5 => 0x0f00_0000 | (r.next_u32() & 0xf000_0000),
                _ => r.next_u32(),
            };
            args(c, &[mask]);
        });
    }

    // --- SpeechInstance_ctor. ------------------------------------------------------------------
    // Branches: the header/field clear, the four event-file pair loop, both calls (stream create
    // with all five argument lanes including t0 = 0x20000, recorded by the fake; speech.inf
    // load with all four a-lanes from a1/a3/t1), and the returned `this`.

    #[test]
    fn speech_instance_ctor_boundary() {
        v0_pair!(new_speech_ctor, a_speech_instance_ctor);
        run_calls(new_speech_ctor, 0x002a_fa68, SEEDS, &|c, r, seed| {
            let this = FIX + 0x7000;
            let sys = STREAM_SYS;
            let stream_array = STREAM_ARRAY;
            fill(c, r, this, 0x920 / 4);
            fill(c, r, sys, 0x20 / 4);
            fill(c, r, stream_array, 0x20 / 4);
            c.g[GP][0] = crate::difftest::GAME_GP as u64;
            put32(c, c.g[GP][0] as u32 + SPEECH_STREAM_GP, sys);
            put32(c, sys, stream_array);
            let a1 = r.next_u32();
            let a2 = r.next_u32();
            let a3 = r.next_u32();
            let t0 = r.next_u32();
            let t1 = match seed % 4 {
                0 => 0,
                _ => 1 + (r.next_u32() & 0x7fff),
            };
            let t2 = r.next_u32();
            // Half the seeds: the speech system's vbase word is a typed object.
            if seed / 4 % 2 == 1 {
                ssx3_game_base::vbase::adopt_vbase(c, sys);
            }
            args(c, &[this, a1, a2, a3, t0, t1, t2]);
        });
    }
}
