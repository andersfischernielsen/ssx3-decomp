//! The reading side of the pad queue, a ring of 30 frames holding a sample of
//! each pad. The timer writes frames and the game reads one per tick.

use crate::abi::{arg, ret, set_ret};
use ssx3_ee_rt::{funcs::GuestFn, Cpu};

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0032_6b48, a_advance_read, "PadQueue_AdvanceWrite"),
    (0x0032_6ca0, a_pad_status, "PadQueue_GetPadStatus"),
    (0x0032_6cc8, a_pad_channels, "PadQueue_GetPadData"),
];

const FRAMES: u32 = 30;
const READ_INDEX: u32 = 0x2ee0;
const WRITE_INDEX: u32 = 0x2ee4;

/// A sample is a status word and 24 channels. A frame has room for four.
const SAMPLE_SIZE: u32 = 0x64;
const FRAME_SIZE: u32 = 4 * SAMPLE_SIZE;
const CHANNELS: u32 = 4;

/// Move to the next frame and return true, or stay and return false when the
/// timer has not finished it. The game's name for this says "write", but it
/// moves the read index.
fn advance_read(c: &mut Cpu, queue: u32) -> bool {
    let read = c.lw(queue.wrapping_add(READ_INDEX)) as u32;
    let write = c.lw(queue.wrapping_add(WRITE_INDEX)) as u32;
    let next = read.wrapping_add(1) % FRAMES;
    if next == write {
        return false;
    }
    c.sw(queue.wrapping_add(READ_INDEX), next as u64);
    true
}

/// The sample of `pad` in the frame being read.
fn sample(c: &mut Cpu, queue: u32, pad: u32) -> u32 {
    let read = c.lw(queue.wrapping_add(READ_INDEX)) as u32;
    queue
        .wrapping_add(read.wrapping_mul(FRAME_SIZE))
        .wrapping_add(pad.wrapping_mul(SAMPLE_SIZE))
}

/// How many channels the pad delivered, 0 when it was not there.
fn pad_status(c: &mut Cpu, queue: u32, pad: u32) -> u32 {
    let sample = sample(c, queue, pad);
    c.lw(sample) as u32
}

/// The address of the pad's channels.
fn pad_channels(c: &mut Cpu, queue: u32, pad: u32) -> u32 {
    sample(c, queue, pad).wrapping_add(CHANNELS)
}

fn a_advance_read(c: &mut Cpu) {
    let moved = advance_read(c, arg(c, 0));
    set_ret(c, moved as u32);
    ret(c);
}

fn a_pad_status(c: &mut Cpu) {
    let status = pad_status(c, arg(c, 0), arg(c, 1));
    set_ret(c, status);
    ret(c);
}

fn a_pad_channels(c: &mut Cpu) {
    let channels = pad_channels(c, arg(c, 0), arg(c, 1));
    set_ret(c, channels);
    ret(c);
}

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::{fakes, fill, require_paths, Rng, DATA, RA};
    use ssx3_ee_rt::cpu::reg::{A0, A1, SP, V0};

    const QUEUE: u32 = DATA + 0x1000;
    const RESULT: u32 = DATA + 0x30000;

    fn journal(c: &mut Cpu) {
        assert_eq!(c.pc, RA);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT + 8, c.g[SP][0]);
    }

    /// Compare both bodies over `seeds` fixtures on a noisy queue. The old one
    /// must take every path in `paths`, named by its cycle cost.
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
            fill(c, &mut r, QUEUE - 0x400, 0x3800 / 4);
            c.g[A0][0] = (r.next_u32() as u64) << 32 | QUEUE as u64;
            fixture(c, &mut r, seed);
        };
        fakes::boundary_mapped(old, typed, seeds, &setup, fakes::kernel_map, &[]);
        require_paths(old, seeds, paths, &setup);
    }

    // Read indices whose successor wraps, needs an unsigned remainder or
    // overflows, against write indices on, beside and only partly equal to
    // the next frame.
    #[test]
    fn advance_read_boundary() {
        const READS: [u32; 7] = [0, 28, 29, 30, u32::MAX, u32::MAX - 1, 0x7fff_ffff];
        compare(
            0x0032_6b48,
            |c| {
                ssx3_ee::s10::f_00326b48__generated(c);
                journal(c)
            },
            |c| {
                a_advance_read(c);
                journal(c)
            },
            35,
            &[13, 14],
            &|c, _, seed| {
                let read = READS[seed as usize % 7];
                let raw = read.wrapping_add(1);
                let next = raw % 30;
                let writes = [
                    next,
                    next.wrapping_sub(1),
                    next + 1,
                    0x8000_0000 | next,
                    raw,
                ];
                c.bus.write32(QUEUE + 0x2ee0, read);
                c.bus.write32(QUEUE + 0x2ee4, writes[seed as usize / 7]);
            },
        );
    }

    /// The last two frames both scale to one frame before the ring.
    fn frame_and_pad(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let frame = [0, 1, 29, u32::MAX, 0x7fff_ffff][seed as usize % 5];
        let pad = [0, 1, 3, u32::MAX][seed as usize / 5];
        c.bus.write32(QUEUE + 0x2ee0, frame);
        c.g[A1][0] = (r.next_u32() as u64) << 32 | pad as u64;
    }

    #[test]
    fn pad_status_boundary() {
        compare(
            0x0032_6ca0,
            |c| {
                ssx3_ee::s10::f_00326ca0__generated(c);
                journal(c)
            },
            |c| {
                a_pad_status(c);
                journal(c)
            },
            20,
            &[9],
            &frame_and_pad,
        );
    }

    #[test]
    fn pad_channels_boundary() {
        compare(
            0x0032_6cc8,
            |c| {
                ssx3_ee::s10::f_00326cc8__generated(c);
                journal(c)
            },
            |c| {
                a_pad_channels(c);
                journal(c)
            },
            20,
            &[9],
            &frame_and_pad,
        );
    }
}
