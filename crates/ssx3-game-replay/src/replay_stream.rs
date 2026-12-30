//! Replay bookkeeping: the snapshot list, the stream's write cursor and the
//! replay state.

use crate::abi::{ret, set_ret};
use ssx3_ee_rt::{Cpu, funcs::GuestFn};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::replay::{read_frame_list, with_frame, with_frame_list, with_replay};

/// SnapshotList_PushBack called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_push_snapshot(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026e5d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_push_snapshot)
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
        let count = push_snapshot(c, x0, x1);
        set_ret(c, count);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ReplayStream_RewindWrite called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rewind_write(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026e9c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rewind_write)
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
        let cursor = rewind_write(c, x0);
        set_ret(c, cursor);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Replay_SetState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_state(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026f4a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_state)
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
        set_state(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0026_e5d0, a_push_snapshot, "SnapshotList_PushBack"),
    (0x0026_e9c0, a_rewind_write, "ReplayStream_RewindWrite"),
    (0x0026_f4a0, a_set_state, "Replay_SetState"),
];

/// Append `snapshot` and return the new count. Its links are stored before
/// the list is read again, so a snapshot overlapping the list changes both.
fn push_snapshot(c: &mut Cpu, list: u32, snapshot: u32) -> u32 {
    let last = read_frame_list(c, list, |l| l.head);
    with_frame(c, snapshot, |f| {
        f.next = 0;
        f.prev = last;
    });
    let last = read_frame_list(c, list, |l| l.head);
    if last != 0 {
        with_frame(c, last, |f| f.next = snapshot);
    }
    with_frame_list(c, list, |l| {
        let first = l.tail;
        l.head = snapshot;
        if first == 0 {
            l.tail = snapshot;
        }
        let count = (l.num_frames as u32).wrapping_add(1);
        l.num_frames = count as i32;
        count
    })
}

/// Empty the stream and return its cursor, now back at the buffer's start.
fn rewind_write(c: &mut Cpu, stream: u32) -> u32 {
    with_frame(c, stream, |f| {
        let start = f.block;
        f.size = 0;
        f.write_data = start;
        start
    })
}

fn set_state(c: &mut Cpu, replay: u32, state: u32) {
    with_replay(c, replay, |r| r.state = state);
}

fn a_push_snapshot(c: &mut Cpu) {
    adapt(c, e_push_snapshot)
}

fn e_push_snapshot(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(push_snapshot(c, a.w(0), a.w(1))))
}

fn a_rewind_write(c: &mut Cpu) {
    adapt(c, e_rewind_write)
}

fn e_rewind_write(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rewind_write(c, a.w(0))))
}

fn a_set_state(c: &mut Cpu) {
    adapt(c, e_set_state)
}

fn e_set_state(c: &mut Cpu, a: &Args) -> Done {
    set_state(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, RA, Rng, fakes, fill, require_paths};
    use ssx3_ee_rt::cpu::reg::{A0, A1, SP, V0};
    use ssx3_game_base::replay::{ReplayFrameList, adopt_replay, adopt_replay_frame};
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
        typed: fn(&mut Cpu),
        seeds: u32,
        fixture: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = fakes::machine(c, seed, entry as u64, 0);
            c.pc = entry;
            fill(c, &mut r, DATA, 0x800 / 4);
            c.g[A0][0] = (r.next_u32() as u64) << 32 | OBJECT as u64;
            fixture(c, &mut r, seed);
        };
        fakes::boundary_mapped(typed, seeds, &setup, fakes::kernel_map, &[]);
        require_paths(seeds, &setup);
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
                a_push_snapshot(c);
                journal(c)
            },
            240,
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
                // Seeds whose list and frames are pairwise disjoint adopt them (an overlap has no
                // single typed owner; the overlapping seeds stay raw).
                let apart = |a: u32, alen: u64, b: u32, blen: u64| {
                    u64::from(a) + alen <= u64::from(b) || u64::from(b) + blen <= u64::from(a)
                };
                let last_apart = last == 0
                    || last == snapshot
                    || (apart(last, 0x38, snapshot, 0x38) && apart(last, 0x38, OBJECT, 0xc));
                if apart(snapshot, 0x38, OBJECT, 0xc) && last_apart {
                    c.object::<ReplayFrameList>(OBJECT);
                    adopt_replay_frame(c, snapshot);
                    if last != 0 {
                        adopt_replay_frame(c, last);
                    }
                }
            },
        );
        assert!(linked.get() > 0 && unlinked.get() > 0);
    }

    #[test]
    fn rewind_write_boundary() {
        compare(
            0x0026_e9c0,
            |c| {
                a_rewind_write(c);
                journal(c)
            },
            4,
            &|c, _, seed| {
                let start = [0, DATA, 0x8000_0000, u32::MAX][seed as usize];
                c.bus.write32(OBJECT + 4, start);
                if seed % 2 == 1 {
                    adopt_replay_frame(c, OBJECT);
                }
            },
        );
    }

    #[test]
    fn set_state_boundary() {
        compare(
            0x0026_f4a0,
            |c| {
                a_set_state(c);
                journal(c)
            },
            16,
            &|c, _, seed| {
                if seed % 2 == 1 {
                    adopt_replay(c, OBJECT);
                }
            },
        );
    }
}
