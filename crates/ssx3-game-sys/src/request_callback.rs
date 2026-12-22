//! Completion callbacks of file requests.

use crate::abi;
use crate::call::{call_ptr, Flow};
use crate::guest::Addr;
use ssx3_ee_rt::cpu::reg::{A1, A2, A3, RA, SP, T0, V0, V1};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Pointer to the request records, and its page, which a register keeps.
const REQUESTS: Addr = Addr(0x0051_9ad8);
const REQUESTS_PAGE: u64 = 0x0052_0000;
const REQUEST_SIZE: u32 = 0x30;
const RESULT: u32 = 8;
const USER: u32 = 0x14;
const CALLBACK: u32 = 0x28;
/// The top byte of a request id is its slot.
const SLOT_SHIFT: u32 = 24;

const AFTER_CALLBACK: u32 = 0x003d_cfb4;
const FRAME: u32 = 0x20;

/// Store the callback of request `id`, which stays in a0. If the request already
/// has a result, call it at once with the result and the request's user word.
fn set_callback(c: &mut Cpu, id: u32, callback: u64) -> Flow {
    let requests = REQUESTS.lw(c);
    let offset = abi::mult(c, id >> SLOT_SHIFT, REQUEST_SIZE);
    let request = abi::addu(requests, u64::from(offset));
    let at = Addr(request as u32);
    let result = at.off(RESULT).lw(c);
    at.off(CALLBACK).sw(c, callback);

    abi::set_word(c, V0, offset);
    abi::set_reg(c, V1, request);
    abi::set_reg(c, A1, result);
    abi::set_reg(c, A2, REQUESTS_PAGE);
    abi::set_reg(c, A3, u64::from(REQUEST_SIZE));
    abi::set_reg(c, T0, callback);
    if result != 0 {
        let user = at.off(USER).lw(c);
        abi::set_reg(c, A2, user);
        call_ptr(c, callback as u32, AFTER_CALLBACK)?;
    }
    Ok(())
}

fn a_set_callback(c: &mut Cpu) {
    let id = abi::arg(c, 0);
    let callback = abi::arg64(c, 1);
    let sp = abi::r32(c, SP);
    let ra = abi::reg(c, RA);
    abi::set_word(c, SP, sp.wrapping_sub(FRAME));
    // An unwinding callback leaves the frame in place.
    if set_callback(c, id, callback).is_ok() {
        abi::set_word(c, SP, sp);
        abi::set_reg(c, RA, ra);
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x003d_cf70, a_set_callback, "EAFile_SetRequestCallback")];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{fakes, fill, DATA, RA as CALLER, SP as STACK};
    use crate::ssx3_ee::s14;
    use ssx3_ee_rt::cpu::reg::{A0, T1, T2, T3};
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x6d_0000;
    const MAGIC: u32 = 0x3dcf_7081;
    /// 0 returns with a result, 1 without, 2 and 3 unwind before and after work.
    const MODE: u32 = GATE + 4;
    const LOG: u32 = GATE + 0x100;
    const RESULT_LOG: u32 = GATE + 0x400;
    const RECORDS: u32 = GATE + 0x4000;
    const UNWIND: u32 = 0xdead_3dc0;
    /// The callback of a stream's reads.
    const ON_READ: u32 = 0x003e_0170;

    fn log(c: &mut Cpu, at: u32) {
        let lanes = [V0, V1, A0, A1, A2, A3, T0, T1, T2, T3, SP, RA];
        for (i, reg) in lanes.into_iter().enumerate() {
            c.bus.write128(at + 16 * i as u32, abi::gpr128(c, reg));
        }
        for i in 0..32 {
            c.bus.write32(at + 0xc0 + 4 * i as u32, c.f[i]);
        }
        for i in 0..2 {
            c.bus.write64(at + 0x140 + 8 * i as u32, c.lo[i]);
            c.bus.write64(at + 0x150 + 8 * i as u32, c.hi[i]);
        }
        c.bus.write32(at + 0x160, c.pc);
    }

    fn fake_on_read(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_on_read),
                s14::f_003e0170__generated,
            );
        }
        assert_eq!((c.pc, abi::r32(c, SP)), (ON_READ, STACK - FRAME));
        assert_eq!(c.bus.read32(LOG + 0x160), 0, "called twice");
        log(c, LOG);
        let mode = c.bus.read32(MODE);
        if mode != 2 {
            for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                c.g[reg] = [0x4a00_0000_1000_0000 + i as u64, !0];
            }
            c.lo[0] = 77;
            c.hi[0] = 78;
            c.f[12] = 0x3f12_3456;
            if mode != 1 {
                c.g[V0] = [0xbeef_0000_0000_0009, 9];
            }
        }
        if mode >= 2 {
            c.pc = UNWIND;
        } else {
            abi::ret(c);
        }
    }

    // Slots at both ends of the id's top byte, with the rest of the id and the
    // register's upper half set, for pending and completed requests.
    #[test]
    fn ea_file_set_request_callback_boundary() {
        fn run(c: &mut Cpu, entry: GuestFn) {
            let slot = abi::arg(c, 0) >> 24;
            let done = c.bus.read32(RECORDS + slot * 0x30 + 8) != 0;
            entry(c);
            let unwinds = done && c.bus.read32(MODE) >= 2;
            assert_eq!(c.pc, if unwinds { UNWIND } else { CALLER });
            assert_eq!(c.bus.read32(LOG + 0x160) != 0, done);
            log(c, RESULT_LOG);
        }
        fakes::hook(
            addr_of_mut!(s14::OVERRIDE_003E0170),
            fake_on_read,
            fakes::prev_cell(fake_on_read),
        );
        fakes::boundary_mapped(
            |c| run(c, s14::f_003dcf70__generated),
            |c| run(c, a_set_callback),
            64,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x003d_cf70, 0);
                c.pc = 0x003d_cf70;
                c.g[RA][0] |= 0xaced_0123_0000_0000;
                c.lo = [11, 12];
                c.hi = [13, 14];
                c.bus.write32(GATE, MAGIC);
                c.bus.write32(MODE, seed % 4);
                let slot = [0, 1, 0x7f, 0xff][(seed / 4 % 4) as usize];
                let request = RECORDS + slot * 0x30;
                fill(c, &mut r, request, 12);
                let result = [0, 5, 0xffff_fff8, 0x1_0000][(seed / 16) as usize];
                c.bus.write32(request + 8, result);
                c.bus.write32(REQUESTS.0, RECORDS);
                let id = slot << 24 | 0x0012_3456;
                c.g[A0][0] = 0x1357_2468_0000_0000 | u64::from(id);
                c.g[A1][0] = 0x9753_1864_0000_0000 | u64::from(ON_READ);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
