//! The buttons a rider pressed this tick, as the cheat code detector sees them.

use crate::abi;
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::V0;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::rider_handler::with_cheat_fx;

const BOOST: u64 = 0x10;
const JUMP: u64 = 0x20;
const THIRD_BUTTON: u64 = 0x40;

/// Record input `event`: 0 is boost, 1 jump, 2 the third button. Returns the new
/// set, or for any other event the constant the last comparison used.
fn record(c: &mut Cpu, detector: Addr, event: i64) -> u64 {
    let button = match event {
        0 => BOOST,
        1 => JUMP,
        2 => THIRD_BUTTON,
        _ if event < 2 => return 1,
        _ => return 2,
    };
    with_cheat_fx(c, detector.0, |x| {
        let pressed = u64::from(x.m_cheat_state.m_misc) | button;
        x.m_cheat_state.m_misc = pressed as u8;
        pressed
    })
}

fn a_record(c: &mut Cpu) {
    let detector = Addr(abi::arg(c, 0));
    let event = abi::arg64(c, 1) as i64;
    let result = record(c, detector, event);
    abi::set_reg(c, V0, result);
    abi::ret(c);
}

pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x002f_6ac8, a_record, "RiderBase_RecordCheatCodeInput")];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{DATA, fakes, fill};
    use crate::ssx3_ee::s09;
    use ssx3_ee_rt::cpu::reg::{A0, A1};

    const DETECTOR: u32 = DATA + 0x5000;
    const RESULT: u32 = DATA + 0x6000;

    fn run(c: &mut Cpu, entry: GuestFn) {
        entry(c);
        for i in 0..32 {
            c.bus.write128(RESULT + 16 * i as u32, abi::gpr128(c, i));
        }
        c.bus.write32(RESULT + 0x200, c.pc);
    }

    // The three buttons with their bit clear and set, other events, and wide
    // values whose low word is a button.
    #[test]
    fn rider_base_record_cheat_code_input_boundary() {
        fakes::boundary_mapped(
            |c| run(c, s09::f_002f6ac8__generated),
            |c| run(c, a_record),
            40,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x002f_6ac8, 0);
                c.pc = 0x002f_6ac8;
                fill(c, &mut r, DETECTOR, 4);
                let pressed = [0, 0xff, 0x8f, r.next_u32() as u8][(seed / 10) as usize];
                c.bus.write8(DETECTOR + 7, pressed);
                c.g[A0][0] = 0xabcd_1234_0000_0000 | u64::from(DETECTOR);
                c.g[A1][0] = [
                    0,
                    1,
                    2,
                    3,
                    u64::MAX,
                    1 << 63,
                    1 << 32,
                    0x1_0000_0001,
                    0x1_0000_0002,
                    0xffff_ffff_0000_0002,
                ][(seed % 10) as usize];
            },
            fakes::kernel_map,
            &[],
        );
    }
}
