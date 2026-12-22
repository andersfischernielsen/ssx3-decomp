//! Replay bookkeeping: the snapshot list, the stream's write cursor and the
//! replay state.

use crate::abi::{arg, ret, set_ret};
use ssx3_ee_rt::{funcs::GuestFn, Cpu};

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0026_e5d0, a_push_snapshot, "SnapshotList_PushBack"),
    (0x0026_e9c0, a_rewind_write, "ReplayStream_RewindWrite"),
    (0x0026_f4a0, a_set_state, "Replay_SetState"),
];

// The snapshot list.
const LIST_FIRST: u32 = 0;
const LIST_LAST: u32 = 4;
const LIST_COUNT: u32 = 8;
// A snapshot.
const SNAPSHOT_NEXT: u32 = 0x14;
const SNAPSHOT_PREV: u32 = 0x18;
// The stream.
const STREAM_START: u32 = 4;
const STREAM_CURSOR: u32 = 8;
const STREAM_BYTES: u32 = 0x10;
// The replay.
const REPLAY_STATE: u32 = 0;

/// Append `snapshot` and return the new count. Its links are stored before
/// the list is read again, so a snapshot overlapping the list changes both.
fn push_snapshot(c: &mut Cpu, list: u32, snapshot: u32) -> u32 {
    let last = c.lw(list.wrapping_add(LIST_LAST));
    c.sw(snapshot.wrapping_add(SNAPSHOT_NEXT), 0);
    c.sw(snapshot.wrapping_add(SNAPSHOT_PREV), last);
    let last = c.lw(list.wrapping_add(LIST_LAST)) as u32;
    if last != 0 {
        c.sw(last.wrapping_add(SNAPSHOT_NEXT), snapshot as u64);
    }
    let first = c.lw(list.wrapping_add(LIST_FIRST));
    c.sw(list.wrapping_add(LIST_LAST), snapshot as u64);
    if first == 0 {
        c.sw(list.wrapping_add(LIST_FIRST), snapshot as u64);
    }
    let count = (c.lw(list.wrapping_add(LIST_COUNT)) as u32).wrapping_add(1);
    c.sw(list.wrapping_add(LIST_COUNT), count as u64);
    count
}

/// Empty the stream and return its cursor, now back at the buffer's start.
fn rewind_write(c: &mut Cpu, stream: u32) -> u32 {
    let start = c.lw(stream.wrapping_add(STREAM_START)) as u32;
    c.sw(stream.wrapping_add(STREAM_BYTES), 0);
    c.sw(stream.wrapping_add(STREAM_CURSOR), start as u64);
    start
}

fn set_state(c: &mut Cpu, replay: u32, state: u32) {
    c.sw(replay.wrapping_add(REPLAY_STATE), state as u64);
}

fn a_push_snapshot(c: &mut Cpu) {
    let count = push_snapshot(c, arg(c, 0), arg(c, 1));
    set_ret(c, count);
    ret(c);
}

fn a_rewind_write(c: &mut Cpu) {
    let cursor = rewind_write(c, arg(c, 0));
    set_ret(c, cursor);
    ret(c);
}

fn a_set_state(c: &mut Cpu) {
    set_state(c, arg(c, 0), arg(c, 1));
    ret(c);
}

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::{fakes, fill, require_paths, Rng, DATA, RA};
    use ssx3_ee_rt::cpu::reg::{A0, A1, SP, V0};
    use std::cell::Cell;

    /// The list, stream or replay under test, with noise on both sides.
    const OBJECT: u32 = DATA + 0x400;
    const RESULT: u32 = DATA + 0x30000;

    fn journal(c: &mut Cpu) {
        assert_eq!(c.pc, RA);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT + 8, c.g[SP][0]);
    }

    /// Compare both bodies over `seeds` fixtures. The old one must take every
    /// path in `paths`, named by its cycle cost. `a1` starts as noise.
    fn compare(
        entry: u32,
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        seeds: u32,
        paths: &[u64],
        fixture: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = fakes::machine(c, seed, entry as u64, 0);
            c.pc = entry;
            fill(c, &mut r, DATA, 0x800 / 4);
            c.g[A0][0] = (r.next_u32() as u64) << 32 | OBJECT as u64;
            fixture(c, &mut r, seed);
        };
        fakes::boundary_mapped(old, typed, seeds, &setup, fakes::kernel_map, &[]);
        require_paths(old, seeds, paths, &setup);
    }

    // Every pairing of a snapshot and a last node, each either clear of the
    // list or with a link on one of its three words, for an empty and a
    // filled list and four counts.
    #[test]
    fn push_snapshot_boundary() {
        const NODE: u32 = OBJECT + 0x200;
        let (linked, unlinked) = (Cell::new(0), Cell::new(0));
        compare(
            0x0026_e5d0,
            |c| {
                ssx3_ee::s07::f_0026e5d0__generated(c);
                journal(c)
            },
            |c| {
                a_push_snapshot(c);
                journal(c)
            },
            240,
            &[13, 14],
            &|c, r, seed| {
                let snapshots = [
                    OBJECT + 0x100,
                    OBJECT - 0xc,
                    OBJECT - 0x10,
                    OBJECT - 0x14,
                    OBJECT - 0x18,
                ];
                let snapshot = snapshots[seed as usize % 5];
                let lasts = [
                    0,
                    NODE,
                    snapshot,
                    OBJECT - 0xc,
                    OBJECT - 0x10,
                    OBJECT - 0x14,
                ];
                let last = lasts[seed as usize / 5 % 6];
                let first = [0, NODE][seed as usize / 30 % 2];
                let count = [0, 7, 0x7fff_ffff, u32::MAX][seed as usize / 60];
                c.g[A1][0] = (r.next_u32() as u64) << 32 | snapshot as u64;
                c.bus.write32(OBJECT, first);
                c.bus.write32(OBJECT + 4, last);
                c.bus.write32(OBJECT + 8, count);
                let clears_last = snapshot + 0x14 == OBJECT + 4;
                let arm = if last == 0 || clears_last {
                    &unlinked
                } else {
                    &linked
                };
                arm.set(arm.get() + 1);
            },
        );
        assert!(linked.get() > 0 && unlinked.get() > 0);
    }

    #[test]
    fn rewind_write_boundary() {
        compare(
            0x0026_e9c0,
            |c| {
                ssx3_ee::s07::f_0026e9c0__generated(c);
                journal(c)
            },
            |c| {
                a_rewind_write(c);
                journal(c)
            },
            4,
            &[4],
            &|c, _, seed| {
                let start = [0, DATA, 0x8000_0000, u32::MAX][seed as usize];
                c.bus.write32(OBJECT + 4, start);
            },
        );
    }

    #[test]
    fn set_state_boundary() {
        compare(
            0x0026_f4a0,
            |c| {
                ssx3_ee::s07::f_0026f4a0__generated(c);
                assert_eq!(c.bus.read32(OBJECT), c.g[A1][0] as u32);
                journal(c)
            },
            |c| {
                a_set_state(c);
                journal(c)
            },
            16,
            &[2],
            &|_, _, _| {},
        );
    }
}
