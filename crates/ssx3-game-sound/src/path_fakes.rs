//! Fixtures for the tests of PATH, the music library: a platform player whose sound the driver
//! knows, and the current map with its tracks.

use crate::difftest::{Rng, fill};
use crate::driver_fakes::{self, BASE, OBJECT, OTHER, Script, pick, rand64, record};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, SP};
use ssx3_ee_rt::cpu::sx;
use std::ops::Range;

const PLAYER_SLOTS: u32 = 0x004d_3e98;
const PLAYER_COUNT: u32 = 24;
/// The pointers to the platform players.
pub(crate) const PLAYERS: Range<u32> = PLAYER_SLOTS..PLAYER_SLOTS + 4 * PLAYER_COUNT;
/// PATH's globals.
pub(crate) const GLOBALS: Range<u32> = 0x0044_f420..0x0044_f440;
pub(crate) const CURRENT_MAP: u32 = 0x0044_f420;

/// The player [`player`] sets up, and its requests. `MOVED_REQUESTS` are others it may get.
const PLAYER: u32 = OBJECT;
const REQUESTS: u32 = OTHER;
const MOVED_REQUESTS: u32 = OTHER + 0x40;

pub(crate) const MAP: u32 = BASE + 0x5000;
/// The map's nodes, [`NODE_SIZE`] each, the table of their offsets and the patterns.
pub(crate) const NODES: u32 = BASE + 0x6000;
pub(crate) const NODE_SIZE: u32 = 0x10;
pub(crate) const NODE_COUNT: u32 = 16;
const NODE_OFFSETS: u32 = BASE + 0x6400;
const PATTERNS: u32 = BASE + 0x6800;
const PATTERN_COUNT: u32 = 8;
/// Two of the map's tracks.
pub(crate) const TRACK: u32 = BASE + 0x7000;
pub(crate) const OTHER_TRACK: u32 = BASE + 0x7200;
/// For a track's history.
pub(crate) const HISTORY: u32 = BASE + 0x7400;
/// What platform track `track` plays, by the digit `0..PLAYER_SHAPES`: there is no player; it has
/// no sound; it plays a bank's sound without a patch, without a voice, or (twice) with both; or it
/// plays a stream (three times). One time in two, a call moves the player to other requests, another
/// sound or another number of requests.
pub(crate) const PLAYER_SHAPES: u32 = 9;
pub(crate) fn player(c: &mut Cpu, r: &mut Rng, s: &mut Script, track: u32, shape: u32) {
    const NO_REQUEST: u32 = 0x8000_0001;
    driver_fakes::sound_library(r, s);
    driver_fakes::playing_requests(c, r, s);
    let random = r.next_u32();
    let edges = [0, 1, 0x7fff_ffff, 0x8000_0001, u32::MAX, 44_100, random];
    let samples = pick(r, &edges);
    let rate = pick(r, &[0, 1, 22_050, 48_000, u16::MAX]);
    driver_fakes::sound_header(s, rate, samples);
    fill(c, r, PLAYER_SLOTS, PLAYER_COUNT);
    fill(c, r, PLAYER, 0x20);
    fill(c, r, REQUESTS, 0x20);
    for requests in [REQUESTS, MOVED_REQUESTS] {
        for at in (4..0x30).step_by(0xc) {
            let handle = pick(r, &[1, 0x7fff_ff00, NO_REQUEST, 5, 9, 0]);
            c.bus.write32(requests + at, handle);
        }
    }
    let slot = PLAYER_SLOTS.wrapping_add(track.wrapping_shl(2));
    c.bus.write32(slot, if shape == 0 { 0 } else { PLAYER });
    let (sound, patch) = (pick(r, &[7, 7, 3, 0]), pick(r, &[3, 3, 0]));
    c.bus
        .write32(PLAYER, if shape == 1 { NO_REQUEST } else { sound });
    c.bus
        .write32(PLAYER + 4, if shape == 2 { u32::MAX } else { patch });
    // `PATH_PlatGetTrackStatus` keeps the addresses of its outputs here.
    s.stack_addresses(&[PLAYER + 0x48, PLAYER + 0x4c]);
    let bank = (2..=5).contains(&shape);
    c.bus.write8(PLAYER + 0x64, if bank { 0xff } else { 0 });
    let count = pick(r, &[3, 0, 0xff, 1, 2]);
    c.bus.write8(PLAYER + 0x66, count);
    c.bus.write32(PLAYER + 0x6c, REQUESTS);
    match shape {
        3 => c.bus.write32(REQUESTS + 4, NO_REQUEST),
        4 | 5 => c.bus.write32(REQUESTS + 4, pick(r, &[4, 4, 0, 1])),
        _ => {}
    }
    let counts = c.bus.read32(PLAYER + 0x64) & 0xff00_ffff | (r.next_u32() & 3) << 16;
    let (at, word) = pick(r, &[(0x6c, MOVED_REQUESTS), (0, 0x1234), (0x64, counts)]);
    if r.next_u32() % 2 == 0 {
        s.store_at(r.next_u32() % 10, PLAYER + at, word);
    }
}

/// The current map: random nodes, whose offsets are shuffled, and patterns whose lengths are
/// often a few seconds and sometimes past the signed range.
pub(crate) fn map(c: &mut Cpu, r: &mut Rng) {
    fill(c, r, MAP, 0x928 / 4);
    fill(c, r, NODES, NODE_COUNT * NODE_SIZE / 4);
    fill(c, r, NODE_OFFSETS, NODE_COUNT / 2);
    fill(c, r, PATTERNS, 2 * PATTERN_COUNT + 2);
    let patterns = PATTERNS + 4 * (r.next_u32() % 2);
    c.bus.write32(CURRENT_MAP, MAP);
    c.bus.write32(MAP + 0x34, NODES);
    c.bus.write32(MAP + 0x38, NODE_OFFSETS);
    c.bus.write32(MAP + 0x50, patterns);
    let shift = r.next_u32() % NODE_COUNT;
    for node in 0..NODE_COUNT {
        let at = (node + shift) % NODE_COUNT * NODE_SIZE;
        c.bus.write16(NODE_OFFSETS + 2 * node, (at / 4) as u16);
        let pattern = 1 + r.next_u32() % PATTERN_COUNT;
        c.bus.write16(NODES + at, pattern as u16);
        // The next node: bits 20 to 31.
        let next = r.next_u32() % NODE_COUNT;
        let word = c.bus.read32(NODES + at + 8) & 0xf_ffff;
        c.bus.write32(NODES + at + 8, word | next << 20);
        // The grid: bits 20 to 27.
        let grid = pick(r, &[0x44, 0x24, 0x40, 0x04, 0, 0xff, 0x11]);
        let word = c.bus.read32(NODES + at + 4);
        c.bus
            .write32(NODES + at + 4, word & 0xf00f_ffff | grid << 20);
    }
    for pattern in 0..PATTERN_COUNT {
        let random = r.next_u32();
        let length = pick(r, &[8000, random % 0x4000, 0, 1, 0x8000_0001, random]);
        c.bus.write32(patterns + 8 * pattern + 4, length);
    }
}

/// The address of node `node`.
pub(crate) fn node_at(c: &mut Cpu, node: u32) -> u32 {
    NODES + 4 * u32::from(c.bus.read16(NODE_OFFSETS + 2 * node))
}

/// Track `at` of the map, in a node, with platform track `platform`.
pub(crate) fn track(c: &mut Cpu, r: &mut Rng, at: u32, platform: u32) {
    fill(c, r, at, 0x110 / 4);
    let node = r.next_u32() % NODE_COUNT;
    c.bus.write16(at + 0x36, node as u16);
    c.bus.write32(at + 0x54, platform);
    // Bits 4 to 8 count the plays, signed.
    let plays = pick(r, &[0, 1, 2, 3, 15, 16, 31]);
    let word = c.bus.read32(at + 0x20) & !0x1f0;
    c.bus.write32(at + 0x20, word | plays << 4);
    let random = r.next_u32();
    let repeat_ms = pick(r, &[0, 500, random % 0x1000, 0x8000_0001, random]);
    c.bus.write32(at + 0x40, repeat_ms);
}

pub(crate) const MEMSET: u32 = 0x0041_6210;
pub(crate) const QUEUE_APPEND: u32 = 0x003d_0b18;
pub(crate) const COPY_EVENT: u32 = 0x003d_2068;

/// The calls that take an event a function builds on its stack: `memset` clears, and
/// `PATH_QueueAppend` appends as the game's does. They and `PATHI_copyevent` record the event and
/// the header they get.
pub(crate) fn event_queue(s: &mut Script) {
    let words = |c: &mut Cpu, at: u32| [0, 4, 8, 0xc].map(|offset| c.bus.read32(at + offset));
    s.effect(MEMSET, |c, _| {
        let (at, value, size) = (c.g[A0][0] as u32, c.g[A1][0] as u8, c.g[A2][0] as u32);
        for i in 0..size {
            c.bus.write8(at + i, value);
        }
    });
    s.effect(QUEUE_APPEND, move |c, _| {
        let (queue, event) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        record(words(c, queue));
        record(words(c, event));
        // The append's port (a replay has no generated body), which its own boundary test ties
        // to the game's.
        let (_, append, _) = crate::path_events::TYPED
            .iter()
            .find(|(at, ..)| *at == QUEUE_APPEND)
            .expect("PATH_QueueAppend's port");
        append(c);
    });
    s.effect(COPY_EVENT, move |c, _| {
        let queue = c.g[A0][0] as u32;
        record(words(c, queue));
    });
}

/// Sets the word `below` bytes under the caller's stack: what the game reads there where a function
/// it called wrote nothing. The value is the one the typed side has instead.
pub(crate) fn stale_word(c: &mut Cpu, below: u32, value: u32) {
    let stack = c.g[SP][0] as u32;
    c.bus.write32(stack - below, value);
}

pub(crate) const DEBUG_PRINTF: u32 = 0x003d_1658;
pub(crate) const FIND_TRACK: u32 = 0x003d_5290;
pub(crate) const FIND_MAP: u32 = 0x003d_4bb0;
pub(crate) const SELECT_MAP: u32 = 0x003d_5450;
pub(crate) const REFRESH: u32 = 0x002a_efa8;
pub(crate) const STREAM_HANDLE: u32 = 0x002b_2488;

/// What `PATH_status` looks at: PATH on or off, busy or not; a track, its map and its player, each
/// there or not; a player that must be refreshed or not; a handle that is an error, or one that
/// the track's history has or lacks. Returns whether the function gets past its first checks.
pub(crate) fn status(c: &mut Cpu, r: &mut Rng, s: &mut Script) -> bool {
    map(c, r);
    track(c, r, TRACK, 5);
    fill(c, r, PLAYER, 0x20);
    fill(c, r, HISTORY, 0x80);
    let enabled = pick(r, &[1, 1, 1, 1, 0x80, 0]);
    c.bus.write8(0x0044_f42c, enabled);
    let busy = pick(r, &[0, 0, 0, 0, 0, 1, 0x8000_0000]);
    c.bus.write32(0x0044_f430, busy);
    let selected = pick(r, &[1, 1, 1, 1, 1 << 32, 0]);
    s.always(SELECT_MAP, selected);
    let flags = pick(r, &[0, 0x100, 0xffff_feff]);
    c.bus.write32(0x0044_f43c, flags);
    s.always(
        FIND_TRACK,
        pick(r, &[sx(TRACK), sx(TRACK), sx(TRACK), sx(TRACK), 0]),
    );
    let wide = rand64(r) | 1;
    s.always(FIND_MAP, pick(r, &[sx(MAP), sx(MAP), wide, 1 << 32, 0]));
    let player = pick(r, &[PLAYER, PLAYER, PLAYER, PLAYER, 0]);
    c.bus.write32(PLAYER_SLOTS + 4 * 5, player);

    let handle = pick(r, &[7, 0x7fff_ffff, 0, -5i32 as u32]);
    let main = if r.next_u32() % 2 == 0 { 0 } else { handle };
    c.bus.write32(PLAYER + 0x60, main);
    c.bus
        .write32(PLAYER + 0x5c, if main == 0 { handle } else { 9 });
    let random = [(); 3].map(|()| r.next_u32());
    let time = |r: &mut Rng, n: usize| pick(r, &[0, 1, random[n] % 0x4000, random[n]]);
    let (elapsed, remaining, refreshed) = (time(r, 0), time(r, 1), time(r, 2));
    c.bus.write32(PLAYER + 0x48, elapsed);
    c.bus.write32(PLAYER + 0x4c, remaining);
    let dirty = pick(r, &[0, 0, 1, 0x80]);
    c.bus.write8(PLAYER + 0x65, dirty);
    s.effect(REFRESH, move |c, _| c.bus.write32(PLAYER + 0x4c, refreshed));

    if r.next_u32() % 4 == 0 {
        // Busy again under one of the calls.
        s.store_at(r.next_u32() % 4, 0x0044_f430, 1);
    }

    // Its third argument is the handle.
    s.effect(DEBUG_PRINTF, |c, _| record([c.g[A2][0] as u32]));

    let entries = pick(r, &[0, 1, 4, 31]);
    let word = c.bus.read32(TRACK + 0x20) & !0x7_c000;
    c.bus.write32(TRACK + 0x20, word | entries << 14);
    c.bus.write32(TRACK + 0xfc, HISTORY);
    let at = pick(r, &[0, 1, 3, 30]);
    for entry in 0..32 {
        let node = r.next_u32() % NODE_COUNT;
        c.bus.write32(HISTORY + 0x10 * entry, node);
        if entry == at {
            c.bus.write32(HISTORY + 0x10 * entry + 0xc, handle);
        }
    }
    enabled != 0 && busy == 0 && selected != 0
}

/// A song (in `a0`) without a stream, or whose stream and request the driver knows in every way of
/// [`driver_fakes::driver_stream`].
pub(crate) fn song(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
    let stream = seed / 5 % driver_fakes::STREAM_SHAPES;
    let request = seed / 7 % driver_fakes::REQUEST_SHAPES;
    driver_fakes::driver_stream(c, r, s, Some(stream), request);
    let handle = u64::from(r.next_u32() >> 1);
    let second = pick(r, &[handle, handle, handle, 0, -1i64 as u64, -8i64 as u64]);
    let first = if seed % 5 == 0 {
        pick(r, &[-1i64 as u64, 1 << 63])
    } else {
        handle
    };
    s.answers(STREAM_HANDLE, &[first, second]);
    c.g[A0][0] = driver_fakes::pointer(r, OTHER);
}
