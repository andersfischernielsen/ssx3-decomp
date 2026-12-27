//! The set of HUD messages a rider is showing, kept as one bit per message id.

use crate::abi;
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, T3, T4, T5, V0, V1};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{read_hud_fx, read_metrix, with_metrix};

/// Address of the bit set inside the metrix (`active_fx_list_cache`).
const ACTIVE_BITS: u32 = 0x1b8;

/// A message record starts with its id. This id has no bit.
const MESSAGE_SIZE: u64 = 0x9c;
const UNTRACKED_ID: u64 = 0x34;

const BIT_INDEX: u32 = 31;
const WORD_INDEX: u64 = !31;
const LOOP_HEAD: u32 = 0x0011_7440;

/// Address and mask of the bit for `id`.
fn bit(bits: u64, id: u64) -> (u64, u64) {
    let word = abi::addu(bits, abi::sra(id & WORD_INDEX, 3));
    (word, sx(1 << (id as u32 & BIT_INDEX)))
}

/// Set the bit of every listed message. A due event sees the loop's registers at
/// the back edge, and the loop goes on from what the event leaves in them.
fn add_listed(c: &mut Cpu) {
    abi::set_reg(c, T5, UNTRACKED_ID);
    abi::set_reg(c, T4, WORD_INDEX);
    abi::set_reg(c, T3, 1);
    abi::set_reg(c, T1, abi::reg(c, T2));
    abi::set_reg(c, T0, 0);
    loop {
        let metrix = Addr(abi::r32(c, A2));
        let messages = read_metrix(c, metrix.0, |m| m.hu_dfx);
        let record = abi::addu(abi::reg(c, T0), sx(messages));
        let id = sx(read_hud_fx(c, record as u32, |f| f.id) as u32);
        abi::set_reg(c, V1, id);
        if id != UNTRACKED_ID {
            let (word, mask) = bit(abi::reg(c, T1), id);
            let at = Addr(word as u32);
            let merged = c.peek_at(&[at.0], |c| at.lw(c)) | mask;
            c.lend_at(&[at.0], |c| at.sw(c, merged));
            abi::set_reg(c, V1, merged);
            abi::set_reg(c, A0, mask);
        }
        let count = sx(read_metrix(c, metrix.0, |m| m.num_hu_dfx) as u32);
        let next = abi::addu(abi::reg(c, A3), 1);
        let more = abi::slt(next, count);
        abi::set_reg(c, A3, next);
        abi::set_reg(c, V0, more);
        abi::set_reg(c, T0, abi::addu(abi::reg(c, T0), MESSAGE_SIZE));
        if more == 0 {
            return;
        }
        if event_due(c) {
            deliver_event_here(c, LOOP_HEAD);
        }
    }
}

/// Whether message `id` is showing. Without a list none is. A changed list is
/// merged into the bits first.
fn is_active(c: &mut Cpu, metrix: u64) -> bool {
    abi::set_reg(c, A2, metrix);
    let base = Addr(metrix as u32);
    if read_metrix(c, base.0, |m| m.hu_dfx) == 0 {
        return false;
    }
    abi::set_word(c, T2, base.off(ACTIVE_BITS).0);
    if read_metrix(c, base.0, |m| m.is_active_fx_list_cache_invalid) != 0 {
        abi::set_reg(c, A3, 0);
        if read_metrix(c, base.0, |m| m.num_hu_dfx) > 0 {
            add_listed(c);
        }
        let at = abi::r32(c, A2);
        with_metrix(c, at, |m| m.is_active_fx_list_cache_invalid = 0);
    }
    let (word, mask) = bit(abi::reg(c, T2), abi::reg(c, A1));
    abi::set_reg(c, V1, word);
    abi::set_reg(c, A0, mask);
    let at = word as u32;
    // A word of the metrix's own bit set (ids below 64) is a typed field; any other address
    // (a larger id, registers an event changed) is read through a window.
    let slot = at.wrapping_sub(base.off(ACTIVE_BITS).0);
    let value = if slot == 0 || slot == 4 {
        sx(read_metrix(c, base.0, |m| {
            m.active_fx_list_cache[slot as usize / 4]
        }))
    } else {
        c.peek_at(&[at], |c| Addr(at).lw(c))
    };
    value & mask != 0
}

fn a_is_active(c: &mut Cpu) {
    let metrix = abi::arg64(c, 0);
    let active = is_active(c, metrix);
    abi::set_reg(c, V0, u64::from(active));
    abi::ret(c);
}

pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0011_7400, a_is_active, "RiderMetrix_IsHUDMessageActive")];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, RA as CALLER, fakes, fill};
    use crate::ssx3_ee::s00;

    const MESSAGES: u32 = 0x1b0;
    const MESSAGE_COUNT: u32 = 0x1b4;
    const BITS_STALE: u32 = 0x1c0;
    const METRIX: u32 = DATA + 0x5000;
    const OTHER_METRIX: u32 = DATA + 0x5400;
    const LIST: u32 = DATA + 0x6000;
    const OTHER_LIST: u32 = DATA + 0x7000;
    /// A list address without low bits.
    const FAR_LIST: u32 = (DATA + 0x1_ffff) & !0xffff;
    const EVENTS: u32 = DATA + 0x8000;
    /// What an event does to the loop's registers.
    const CHANGE: u32 = EVENTS + 4;
    const EVENT_LOG: u32 = EVENTS + 0x100;
    const RESULT: u32 = DATA + 0x9000;

    fn log(c: &mut Cpu, at: u32) {
        for i in 0..32 {
            c.bus.write128(at + 16 * i as u32, abi::gpr128(c, i));
        }
        c.bus.write32(at + 0x200, c.pc);
    }

    fn run(c: &mut Cpu, entry: GuestFn) {
        entry(c);
        // The events overwrite pc, the return restores it.
        assert_eq!(c.pc, CALLER);
        log(c, RESULT);
    }

    /// Log the registers at the back edge, change one the loop reads again and
    /// ask for an unwind, which this loop ignores.
    fn event(c: &mut Cpu) -> bool {
        let n = c.bus.read32(EVENTS);
        assert!(n < 8, "runaway loop");
        c.bus.write32(EVENTS, n + 1);
        log(c, EVENT_LOG + 0x210 * n);
        if n == 0 {
            match c.bus.read32(CHANGE) {
                1 => c.g[A2][0] = u64::from(OTHER_METRIX),
                2 => c.g[T1][0] = u64::from(OTHER_METRIX + ACTIVE_BITS),
                3 => c.g[A3][0] = 2,
                4 => c.g[T0][0] = 3 * MESSAGE_SIZE,
                5 => c.g[T2][0] = u64::from(OTHER_METRIX + ACTIVE_BITS),
                6 => c.g[A1][0] = 0x21,
                7 => {
                    c.g[A2][0] = u64::from(OTHER_METRIX);
                    c.bus.write32(OTHER_METRIX + MESSAGE_COUNT, 0x8000_0004);
                }
                _ => {}
            }
        }
        true
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x0011_7400, 0);
        c.pc = 0x0011_7400;
        let lists = [(METRIX, LIST), (OTHER_METRIX, OTHER_LIST), (0, FAR_LIST)];
        for (metrix, list) in lists {
            fill(c, &mut r, list, 6 * 0x27);
            if metrix != 0 {
                fill(c, &mut r, metrix + 0x1a0, 12);
                c.bus.write32(metrix + MESSAGES, list);
                c.bus.write32(metrix + MESSAGE_COUNT, 4);
                c.bus.write32(metrix + BITS_STALE, 1);
            }
            // Ids in both words, on their edges, and the untracked one.
            for (i, id) in [0x34, 0x1f, 0x20, 0x3f, 0, 0x34].into_iter().enumerate() {
                let id = match seed % 5 {
                    0 if id != 0x34 => r.next_u32() & 0x3f,
                    // Not the untracked id, and a bit far behind the set.
                    1 if i == 0 => 0x1_0034,
                    _ => id,
                };
                c.bus.write32(list + 0x9c * i as u32, id);
            }
        }
        c.g[A0][0] = 0x8765_0001_0000_0000 | u64::from(METRIX);
    }

    // No list, a clean and a stale set, empty, negative, single and full lists.
    // The id is tested in both words, with a wide register and a negative one.
    // Each field also gets a value whose low half has another sign or is zero.
    #[test]
    fn rider_metrix_is_hud_message_active_boundary() {
        fakes::boundary_mapped(
            |c| run(c, s00::f_00117400__generated),
            |c| run(c, a_is_active),
            96,
            &|c, seed| {
                setup(c, seed);
                let count = [4, 0, 0x8000_0001, 1, 2, 6][(seed / 2 % 6) as usize];
                c.bus.write32(METRIX + MESSAGE_COUNT, count);
                match seed % 8 {
                    0 => c.bus.write32(METRIX + MESSAGES, 0),
                    1 | 2 => c.bus.write32(METRIX + BITS_STALE, 0),
                    3 => c.bus.write32(METRIX + BITS_STALE, 0x8000_0000),
                    4 => c.bus.write32(METRIX + MESSAGES, FAR_LIST),
                    _ => {}
                }
                // Known bits around the edges of both words.
                c.bus.write32(METRIX + ACTIVE_BITS, 0x8000_0001);
                c.bus.write32(METRIX + ACTIVE_BITS + 4, 0x0010_0002);
                c.g[A1][0] = [
                    0,
                    1,
                    0x1f,
                    0x20,
                    0x21,
                    0x34,
                    0x3f,
                    0xabcd_0000_0000_0020,
                    0xffff_ffff_ffff_ffff,
                    0xffff_ffff_ffff_ffe1,
                    0x40,
                    2,
                ][(seed / 8) as usize];
            },
            fakes::kernel_map,
            &[],
        );
    }

    // An event at every back edge. It sees the loop's registers, and the loop
    // and the final test go on from the ones it leaves.
    #[test]
    fn rider_metrix_is_hud_message_active_events_boundary() {
        fakes::boundary_mapped(
            |c| run(c, s00::f_00117400__generated),
            |c| run(c, a_is_active),
            40,
            &|c, seed| {
                setup(c, seed);
                c.bus.write32(CHANGE, seed % 8);
                c.hooks.event = event;
                c.next_event = 0;
                c.g[A1][0] = [0x20, 0x1f, 0x3f, 0, 5][(seed / 8) as usize];
            },
            |_, _| fakes::Map::Keep,
            &[],
        );
        // Three back edges in a list of four.
        let mut c = crate::difftest::fresh();
        setup(&mut c, 1);
        c.hooks.event = event;
        c.next_event = 0;
        a_is_active(&mut c);
        assert_eq!(c.bus.read32(EVENTS), 3);
        assert_eq!(c.bus.read32(EVENT_LOG + 0x200), LOOP_HEAD);
    }
}
