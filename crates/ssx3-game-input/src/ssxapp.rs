//! The application's timer callback, driving the native pad queue.

use crate::abi;
use crate::call::Unwound;
use crate::inputparse::pad_queue_poll;
use ssx3_ee_rt::cpu::reg::{GP, RA};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

const TICK: u32 = 0x0022_7f58;
const PAD_QUEUE_GP: u32 = 0x850;

pub fn ssx_app_tick(c: &mut Cpu, queue: u32) -> Result<(), Unwound> {
    if queue != 0 {
        pad_queue_poll(c, queue)?;
    }
    Ok(())
}

fn tick_adapter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let slot = (c.g[GP][0] as u32).wrapping_sub(PAD_QUEUE_GP);
    let queue = c.lw(slot) as u32;
    if ssx_app_tick(c, queue).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(TICK, tick_adapter, "SSXApp_Tick")];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{boundary_mapped, machine, Map, FAKE};
    use crate::difftest::{DATA, GAME_GP};

    fn internal_poll(_: &mut Cpu, call: &[u64; 7]) -> Map {
        if call[0] as u32 == 0x0032_6b88 {
            Map::Drop(0)
        } else {
            Map::Keep
        }
    }

    /// Compose the real old poll: absent queue, zero/negative/four-device counts,
    /// cursor wrap, adjusted read slots and callee unwinds.
    #[test]
    fn timer_callback_matches_with_the_real_pad_queue() {
        boundary_mapped(
            ssx3_ee::s05::f_00227f58__generated,
            tick_adapter,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, TICK as u64, 4);
                c.pc = TICK;
                let queue = DATA;
                c.bus.write32(
                    GAME_GP - PAD_QUEUE_GP,
                    if seed % 5 == 0 { 0 } else { queue },
                );
                let count = if seed % 9 == 0 { u32::MAX } else { seed % 5 };
                c.bus.write32(queue + 0x2ee8, count);
                c.bus.write32(
                    queue + 0x2ee4,
                    if seed % 3 == 0 { 29 } else { r.next_u32() % 30 },
                );
                for i in 0..4u32 {
                    let device = DATA + 0x4000 + 0x40 * i;
                    let table = DATA + 0x5000 + 0x40 * i;
                    c.bus.write32(queue + 0x2eec + 4 * i, device);
                    c.bus.write32(device, table);
                    c.bus
                        .write16(table + 0x10, (r.next_u32() as i16 as i32 & !3) as u16);
                    c.bus.write32(table + 0x14, FAKE + 0x10 * i);
                }
            },
            internal_poll,
            &[],
        );
    }
}
