//! `WScriptMan_EventQueuePop` (0x30c820) and `WScriptMan_EventQueuePeek` (0x30c870), native: the
//! reading end of the manager's mission menu queue (`tMissionMenuQueue`, `man+0x1c4`).
//!
//! The queue is typed (`ssx3_game_base::wscript_state::MissionMenuQueue`, issue #407): the read
//! position (`current`), the write position (`next`), then sixteen 12-byte entries. Equal
//! positions mean it is empty. Both answer the address of the oldest entry, inside the typed
//! queue: a caller reads the entry through `read_menu_queue` (or a `peek_span` window), never
//! raw. One typed access per call. Left out on purpose: cycle charges, `HI` and `LO`, and the
//! scratch registers (every caller reads `v0`).

use crate::abi::{ret, set_ret};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::wscript_state::{MissionMenuQueue, read_menu_queue, with_menu_queue};

const ENTRY_SIZE: u32 = 0xc;
const CAPACITY: i32 = MissionMenuQueue::ENTRIES as i32;

/// The address of entry `at` of the queue at `queue` (the position as the old body scaled it:
/// a 32-bit product, also for positions outside the ring).
fn entry_addr(queue: u32, at: i32) -> u32 {
    queue
        .wrapping_add(MissionMenuQueue::QUEUE)
        .wrapping_add((at as u32).wrapping_mul(ENTRY_SIZE))
}

/// `Event* WScriptMan_EventQueuePeek(EventQueue* queue)` (0x30c870): the oldest entry, or null.
fn event_queue_peek(c: &mut Cpu, queue: u32) -> u32 {
    let (current, next) = read_menu_queue(c, queue, |q| (q.current, q.next));
    if current == next {
        0
    } else {
        entry_addr(queue, current)
    }
}

/// `Event* WScriptMan_EventQueuePop(EventQueue* queue)` (0x30c820): take the oldest entry out of
/// the queue. The entry stays where it is until the ring comes round. Null when the queue is
/// empty.
fn event_queue_pop(c: &mut Cpu, queue: u32) -> u32 {
    let taken = with_menu_queue(c, queue, |q| {
        let at = q.current;
        (at != q.next).then(|| {
            q.current = at.wrapping_add(1) % CAPACITY;
            at
        })
    });
    taken.map_or(0, |at| entry_addr(queue, at))
}

fn a_event_queue_pop(c: &mut Cpu) {
    adapt(c, e_event_queue_pop)
}

fn e_event_queue_pop(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(event_queue_pop(c, a.w(0))))
}

fn a_event_queue_peek(c: &mut Cpu) {
    adapt(c, e_event_queue_peek)
}

fn e_event_queue_peek(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(event_queue_peek(c, a.w(0))))
}

/// The replacements of this unit: (address, register adapter, name).
/// WScriptMan_EventQueuePeek called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_event_queue_peek(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030c870;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_event_queue_peek)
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
        let event = event_queue_peek(c, x0);
        set_ret(c, event);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WScriptMan_EventQueuePop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_event_queue_pop(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030c820;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_event_queue_pop)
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
        let event = event_queue_pop(c, x0);
        set_ret(c, event);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0030_c820, a_event_queue_pop, "WScriptMan_EventQueuePop"),
    (0x0030_c870, a_event_queue_peek, "WScriptMan_EventQueuePeek"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, kernel_map};
    use crate::difftest::{DATA, fill, maybe_stale};
    use ssx3_ee_rt::cpu::reg::{A0, V0};

    const MAGIC: u64 = 0x5e0a_4c0a;
    const RESULT: u32 = DATA + 0x1_1000;
    const QUEUE: u32 = DATA + 0x1_1104;
    /// The positions in the queue.
    const HEAD: u32 = 0x0;
    const TAIL: u32 = 0x4;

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
    /// ring, negative ones included. Half of the seeds adopt the queue (stale guest bytes under
    /// it).
    fn compare(entry: u32, typed: GuestFn) {
        fakes::boundary_mapped(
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
                maybe_stale::<MissionMenuQueue>(c, &mut r, QUEUE);
            },
            kernel_map,
            &[],
        );
    }

    #[test]
    fn event_queue_pop_boundary() {
        compare(0x0030_c820, |c| drain(c, a_event_queue_pop));
    }

    #[test]
    fn event_queue_peek_boundary() {
        compare(0x0030_c870, |c| drain(c, a_event_queue_peek));
    }
}
