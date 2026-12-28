//! Update of a rider that is standing still: only its world matrix is rebuilt.

use crate::abi;
use crate::call::call_ptr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, RA, SP};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::vbase::vbase;

const BUILD_WORLD_MATRIX: u32 = 0x0011_e098;
const AFTER_BUILD: u32 = 0x0013_6968;
const FRAME: u32 = 0x10;

/// The state's first word is the rider (`cStaticMotion`'s `_vb$6cRider` word, read with
/// `vbase`: typed once the handler adopts it; `a0` gets it sign-extended, as the old `lw`).
/// Every other register passes through, and an unwinding callee leaves the frame in place.
fn a_update(c: &mut Cpu) {
    let sp = abi::r32(c, SP);
    let ra = abi::reg(c, RA);
    abi::set_word(c, SP, sp.wrapping_sub(FRAME));
    let state = abi::arg(c, 0);
    let rider = sx(vbase(c, state));
    abi::set_reg(c, A0, rider);
    if call_ptr(c, BUILD_WORLD_MATRIX, AFTER_BUILD).is_ok() {
        abi::set_word(c, SP, sp);
        abi::set_reg(c, RA, ra);
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0013_6958, a_update, "RiderStaticState_Update")];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, SP as STACK, adopt_stale, fakes};
    use crate::ssx3_ee::{s00, s01};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3, V0, V1};
    use ssx3_game_base::vbase::VbPtr;
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x6b_0000;
    const MAGIC: u32 = 0x1369_58e0;
    /// 0 returns with a result, 1 without, 2 and 3 unwind before and after work.
    const MODE: u32 = GATE + 4;
    const ENTRY: u32 = GATE + 0x100;
    const EXIT: u32 = GATE + 0x400;
    const STATE: u32 = GATE + 0x20;
    const RIDER: u32 = GATE + 0x40;
    const UNWIND: u32 = 0xdead_1360;

    fn log(c: &mut Cpu, at: u32) {
        let lanes = [V0, V1, A0, A1, A2, A3, T0, T1, T2, T3, SP, RA];
        for (i, reg) in lanes.into_iter().enumerate() {
            c.bus.write128(at + 16 * i as u32, abi::gpr128(c, reg));
        }
        for i in 0..32 {
            c.bus.write32(at + 0xc0 + 4 * i as u32, c.f[i]);
        }
        c.bus.write32(at + 0x140, c.pc);
    }

    fn fake_build(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c, fakes::prev_cell(fake_build), s00::f_0011e098__generated);
        }
        assert_eq!((c.pc, abi::r32(c, SP)), (BUILD_WORLD_MATRIX, STACK - FRAME));
        log(c, ENTRY);
        let mode = c.bus.read32(MODE);
        if mode != 2 {
            c.bus.write32(RIDER, 0x5eed_0001);
            c.g[A0] = [0xfeed_0000_1234_5678, 7];
            c.g[T0] = [0xfeed_0000_8765_4321, 8];
            c.f[12] = 0x3f12_3456;
            if mode != 1 {
                c.g[V0] = [0xbeef_0000_0000_0009, 9];
                c.f[0] = 0x3f65_4321;
            }
        }
        if mode >= 2 {
            c.pc = UNWIND;
        } else {
            abi::ret(c);
        }
    }

    fn run(c: &mut Cpu, entry: GuestFn) {
        entry(c);
        assert_ne!(c.bus.read32(ENTRY + 0x140), 0);
        assert_eq!(c.pc == UNWIND, c.bus.read32(MODE) >= 2);
        log(c, EXIT);
    }

    #[test]
    fn rider_static_state_update_boundary() {
        fakes::hook(
            addr_of_mut!(s00::OVERRIDE_0011E098),
            fake_build,
            fakes::prev_cell(fake_build),
        );
        fakes::boundary(
            |c| run(c, s01::f_00136958__generated),
            |c| run(c, a_update),
            8,
            &|c, seed| {
                fakes::machine(c, seed, 0x0013_6958, 0);
                c.pc = 0x0013_6958;
                c.g[RA][0] |= 0xaced_0123_0000_0000;
                c.bus.write32(GATE, MAGIC);
                c.bus.write32(MODE, seed % 4);
                c.bus.write32(STATE, seed / 4 << 31 | RIDER);
                c.g[A0][0] = 0x1357_2468_0000_0000 | u64::from(STATE);
                // Odd seeds: the `_vb$6cRider` word is a live typed word with wrong bytes
                // behind it, so a raw read of it fails the test.
                if seed % 2 == 1 {
                    adopt_stale::<VbPtr>(c, STATE);
                }
            },
        );
    }
}
