//! Fixtures for the tests of the audio system: its queue of sounds to play, the paths of its files,
//! and an avalanche near a listener.

use crate::difftest::{self, Rng, elf_image, fill};
use crate::driver_fakes::{BASE, OBJECT, Script, VIRTUAL_A, method, pick, pointer, record};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A2, GP};
use std::ops::Range;
use std::sync::OnceLock;

pub(crate) const BANK_LOAD: u32 = 0x0028_bd10;
pub(crate) const MEMSET: u32 = 0x0041_6210;
pub(crate) const GET_GAIN: u32 = 0x0028_7968;
pub(crate) const GET_LISTENER: u32 = 0x0028_8a20;
pub(crate) const PLAY_PUSHED: u32 = 0x0029_06b8;

/// The audio system, 0x6100 bytes, and two sets of what it points to: one that it starts with and
/// one that a call may replace it with.
pub(crate) const AUDIO: u32 = BASE + 0x8000;
const CHANNELS: [u32; 2] = [BASE + 0xe100, BASE + 0xe110];
const MONITORS: [u32; 2] = [BASE + 0xe200, BASE + 0x6000];
const MONITOR_SIZE: u32 = 0xc00;
/// The tables of a monitor's queue, `TABLE_SIZE` bytes each, by the offset of their pointers.
const TABLES: u32 = BASE + 0xf000;
const TABLE_SIZE: u32 = 0x80;
const QUEUE_TABLES: [u32; 14] = [
    0x20, 0x34, 0x38, 0x3c, 0x60, 0x64, 0x68, 0x6c, 0x70, 0x74, 0x78, 0x7c, 0x80, 0x84,
];
const MONITOR_COUNT: u32 = 0x1f4;

/// An audio system whose queue holds up to three sounds. One time in two, a call gives it another
/// monitor or other channels, or adds or removes sounds.
pub(crate) fn audio(c: &mut Cpu, r: &mut Rng, s: &mut Script) {
    fill(c, r, AUDIO, 0x100);
    fill(c, r, TABLES, 16 * TABLE_SIZE / 4);
    c.bus.write32(AUDIO, MONITORS[0]);
    c.bus.write32(AUDIO + 4, TABLES + 14 * TABLE_SIZE);
    c.bus.write32(AUDIO + 8, TABLES + 15 * TABLE_SIZE);
    c.bus.write32(AUDIO + 0x118, CHANNELS[0]);
    let first = r.next_u32() % 2;
    for (i, monitor) in (0..).zip(MONITORS) {
        c.bus
            .write32(CHANNELS[i as usize], MONITORS[(first + i) as usize % 2]);
        fill(c, r, monitor, MONITOR_SIZE / 4);
        for (n, at) in (0..).zip(QUEUE_TABLES) {
            // The two monitors have the same tables in another order.
            let table = TABLES + (n + 3 * i) % 14 * TABLE_SIZE;
            c.bus.write32(monitor + 0x1d8 + at, table);
        }
        let count = r.next_u32() % 3;
        c.bus.write32(monitor + MONITOR_COUNT, count);
    }
    if r.next_u32() % 2 == 0 {
        let count = r.next_u32() % 4;
        let (at, value) = pick(
            r,
            &[
                (AUDIO, MONITORS[1]),
                (AUDIO + 0x118, CHANNELS[1]),
                (CHANNELS[0], MONITORS[0]),
                (CHANNELS[0], MONITORS[1]),
                (MONITORS[0] + MONITOR_COUNT, count),
                (MONITORS[1] + MONITOR_COUNT, count),
            ],
        );
        s.store_at(r.next_u32() % 20, at, value);
    }
}

/// The game's texts for the paths of the sound files, and the longest character of its C library,
/// without which `sprintf` makes no text: copying all of the game's image takes too long.
pub(crate) fn texts(c: &mut Cpu) {
    const RANGES: [Range<u32>; 3] = [
        0x0045_5140..0x0045_5144,
        0x0048_32f0..0x0048_3440,
        0x004a_3580..0x004a_37e8,
    ];
    static TEXTS: OnceLock<Vec<(u32, u8)>> = OnceLock::new();
    let texts = TEXTS.get_or_init(|| {
        let mut image = difftest::fresh();
        elf_image(&mut image);
        let bytes = RANGES.into_iter().flatten();
        bytes.map(|at| (at, image.bus.read8(at))).collect()
    });
    for &(at, byte) in texts {
        c.bus.write8(at, byte);
    }
}

/// Text of up to `longest` characters at `at`.
pub(crate) fn text(c: &mut Cpu, r: &mut Rng, at: u32, longest: u32) {
    let length = pick(r, &[0, 1, 9, longest]);
    for i in 0..length {
        let byte = pick(r, b"ab%\\.");
        c.bus.write8(at + i, byte);
    }
    c.bus.write8(at + length, 0);
}

/// Records the text at `at`, for a path on the caller's stack.
pub(crate) fn record_text(c: &mut Cpu, at: u32) {
    let bytes = (at..).map(|at| u32::from(c.bus.read8(at)));
    let text: Vec<u32> = bytes.take_while(|&byte| byte != 0).collect();
    record(text);
}

/// The load of a bank must get the right path.
pub(crate) fn record_path(s: &mut Script) {
    s.effect(BANK_LOAD, |c, _| record_text(c, c.g[A2][0] as u32));
}

/// The methods of [`avalanche`]'s listener, and the one that [`stop_method`] gives the monitors.
pub(crate) const LISTENER_INDEX: u32 = VIRTUAL_A;
pub(crate) const LISTENER_POSITION: u32 = VIRTUAL_A + 0x10;
pub(crate) const STOP: u32 = VIRTUAL_A + 0x20;
/// Where the listener is.
pub(crate) const POSITION: u32 = OBJECT + 0xf00;

/// A rider that listens, which it returns, and an avalanche with some of its nodes near it.
pub(crate) fn avalanche(c: &mut Cpu, r: &mut Rng, s: &mut Script) -> u32 {
    const RIDER: u32 = OBJECT;
    const METHODS: u32 = OBJECT + 0x800;
    const NODES: u32 = OBJECT + 0x2000;
    const NODE_SIZE: u32 = 0x300;
    const DATA: u32 = OBJECT + 0xe00;
    const SLOTS: u32 = 0x0053_8938;
    fill(c, r, RIDER, 0x200);
    c.bus.write32(RIDER + 0x6c0, METHODS);
    for (slot, target) in [(0x28, LISTENER_POSITION), (0x38, LISTENER_INDEX)] {
        method(c, r, METHODS + slot, target);
        s.virtual_lanes(target, 1);
    }
    s.always(LISTENER_POSITION, pointer(r, POSITION));

    let gp = c.g[GP][0] as u32;
    c.bus.write32(gp - 0x3cbc, 1.0e6f32.to_bits());
    c.bus.write32(gp - 0x3cb8, 100.0f32.to_bits());
    let mut near = |c: &mut Cpu, at: u32| {
        for lane in 0..3 {
            let v = pick(r, &[-20.0f32, -1.0, 0.5, 3.0, 25.0]);
            c.bus.write32(at + 4 * lane, v.to_bits());
        }
    };
    near(c, POSITION);
    for node in (0..4).map(|n| NODES + NODE_SIZE * n) {
        near(c, node + 0x60);
    }
    let nodes = r.next_u32() % 5;
    for n in 0..nodes {
        let (node, data) = (NODES + NODE_SIZE * n, DATA + 0x20 * n);
        if r.next_u32() % 4 == 0 {
            c.bus.write32(node + 0x68, 5000.0f32.to_bits());
        }
        let scale = pick(r, &[0.5f32, 1.0, 7.25]);
        c.bus.write32(node + 0xb0, scale.to_bits());
        c.bus.write32(node + 0x2e0, data);
        let next = if n + 1 < nodes { node + NODE_SIZE } else { 0 };
        c.bus.write32(node + 0x2e4, next);
        c.bus.write16(data + 0xf0, pick(r, &[0, 1, 2]));
    }
    let slot = SLOTS + 0x1c * (r.next_u32() % 16);
    c.bus.write32(slot, 1);
    c.bus.write32(slot + 4, if nodes == 0 { 0 } else { NODES });
    RIDER
}

/// Gives both monitors the method that takes a sound's callback away, and the game its key.
pub(crate) fn stop_method(c: &mut Cpu, r: &mut Rng, s: &mut Script) {
    const METHODS: u32 = OBJECT + 0x880;
    for monitor in MONITORS {
        c.bus.write32(monitor + 0xab0, METHODS);
    }
    method(c, r, METHODS + 0x18, STOP);
    s.virtual_lanes(STOP, 2);
    fill(c, r, 0x004a_36d0, 2);
}
