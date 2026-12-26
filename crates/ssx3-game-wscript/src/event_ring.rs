//! `WScriptMan_EventQueuePop` (0x30c820) and `WScriptMan_EventQueuePeek` (0x30c870), native: the
//! reading end of the script manager's event queue.
//!
//! The queue is a ring in guest memory: the read position, the write position, then sixteen
//! 12-byte events. Equal positions mean it is empty. Left out on purpose: cycle charges, `HI` and
//! `LO`, and the scratch registers (every caller reads `v0`).

use crate::abi::{arg, ret, set_ret};
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;

const HEAD: u32 = 0x0;
const TAIL: u32 = 0x4;
const EVENTS: u32 = 0x8;
const EVENT_SIZE: u32 = 0xc;
const CAPACITY: i32 = 16;

/// The read position and the address of the event there, unless the queue is empty.
fn oldest(c: &mut Cpu, queue: Addr) -> Option<(u32, u32)> {
    let head = queue.off(HEAD).read_u32(c);
    let event = queue.off(EVENTS).off(head.wrapping_mul(EVENT_SIZE));
    (head != queue.off(TAIL).read_u32(c)).then_some((head, event.0))
}

/// `Event* WScriptMan_EventQueuePeek(EventQueue* queue)` (0x30c870): the oldest event, or null.
fn event_queue_peek(c: &mut Cpu, queue: Addr) -> u32 {
    oldest(c, queue).map_or(0, |(_, event)| event)
}

/// `Event* WScriptMan_EventQueuePop(EventQueue* queue)` (0x30c820): take the oldest event out of
/// the queue. The event stays where it is until the ring comes round. Null when the queue is
/// empty.
fn event_queue_pop(c: &mut Cpu, queue: Addr) -> u32 {
    let Some((head, event)) = oldest(c, queue) else {
        return 0;
    };
    let next = (head as i32).wrapping_add(1) % CAPACITY;
    queue.off(HEAD).write_u32(c, next as u32);
    event
}

fn a_event_queue_pop(c: &mut Cpu) {
    let queue = Addr(arg(c, 0));
    let event = event_queue_pop(c, queue);
    set_ret(c, event);
    ret(c);
}

fn a_event_queue_peek(c: &mut Cpu) {
    let queue = Addr(arg(c, 0));
    let event = event_queue_peek(c, queue);
    set_ret(c, event);
    ret(c);
}

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0030_c820, a_event_queue_pop, "WScriptMan_EventQueuePop"),
    (0x0030_c870, a_event_queue_peek, "WScriptMan_EventQueuePeek"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, kernel_map};
    use crate::difftest::{DATA, fill};
    use ssx3_ee::s10;
    use ssx3_ee_rt::cpu::reg::{A0, V0};

    const MAGIC: u64 = 0x5e0a_4c0a;
    const RESULT: u32 = DATA + 0x1_1000;
    const QUEUE: u32 = DATA + 0x1_1104;

    /// Call `f` until the queue has been read past its end, keeping each whole answer.
    fn drain(c: &mut Cpu, f: GuestFn) {
        let queue = c.g[A0][0];
        for i in 0..20 {
            c.g[A0][0] = queue;
            f(c);
            let (event, pc) = (c.g[V0][0], c.pc);
            c.bus.write64(RESULT + 8 * i, event);
            c.bus.write32(RESULT + 0xf0, pc);
        }
    }

    /// Queues that are empty, hold one event, wrap round or are full; read positions outside the
    /// ring, negative ones included.
    fn compare(entry: u32, original: GuestFn, typed: GuestFn) {
        fakes::boundary_mapped(
            original,
            typed,
            400,
            &|c, seed| {
                c.pc = entry;
                let mut r = fakes::machine(c, seed, MAGIC, 0);
                fill(c, &mut r, QUEUE, 2 + 3 * CAPACITY as u32);
                let head = match seed % 4 {
                    0 => [
                        15,
                        16,
                        0x7fff_fffe,
                        0x7fff_ffff,
                        0x8000_0000,
                        u32::MAX,
                        u32::MAX - 15,
                    ][r.next_u32() as usize % 7],
                    _ => r.next_u32() % 16,
                };
                let tail = match seed % 3 {
                    0 => head,
                    _ => r.next_u32() % 16,
                };
                c.bus.write32(QUEUE + HEAD, head);
                c.bus.write32(QUEUE + TAIL, tail);
                c.g[A0][0] = (r.next_u32() as u64) << 32 | QUEUE as u64;
            },
            kernel_map,
            &[],
        );
    }

    #[test]
    fn event_queue_pop_boundary() {
        compare(
            0x0030_c820,
            |c| drain(c, s10::f_0030c820__generated),
            |c| drain(c, a_event_queue_pop),
        );
    }

    #[test]
    fn event_queue_peek_boundary() {
        compare(
            0x0030_c870,
            |c| drain(c, s10::f_0030c870__generated),
            |c| drain(c, a_event_queue_peek),
        );
    }
}
