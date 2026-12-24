//! Show a trick number in one of the rider's message slots.

use crate::abi::{arg64, farg};
use crate::call::Unwound;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::object_calls::{call, enter};
use ssx3_game_base::race::read_metrix;

pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0011_7b88, a_show_hud_number, "RiderMetrix_ShowHUDNumber")];

const FIND_HUD_SLOT: u32 = 0x0011_7a58;
const SHOW_NUMBER: u32 = 0x0011_70a8;

const MESSAGE_SIZE: u32 = 0x9c;

const NO_SLOT: u64 = u64::MAX;

/// Show `number` and answer the slot it went to, or [`NO_SLOT`] without a HUD.
fn show_hud_number(
    c: &mut Cpu,
    metrix: u64,
    kind: u64,
    number: u64,
    style: u64,
    timer: FpuF32,
) -> Result<u64, Unwound> {
    let metrix_at = metrix as u32;
    let table = sx(read_metrix(c, metrix_at, |x| x.hu_dfx));
    if table == 0 {
        return Ok(NO_SLOT);
    }
    c.g[V0][0] = table;
    let slot = call(c, FIND_HUD_SLOT, &[metrix, kind, number, style])?;
    let table = sx(read_metrix(c, metrix_at, |x| x.hu_dfx));
    let message = (table as u32).wrapping_add((slot as u32).wrapping_mul(MESSAGE_SIZE));
    c.g[V0][0] = table;
    c.f[12] = timer.0;
    call(c, SHOW_NUMBER, &[sx(message), kind, number, style])?;
    Ok(slot)
}

fn a_show_hud_number(c: &mut Cpu) {
    let (metrix, kind, number, style) = (arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    let timer = farg(c, 0);
    enter(c, 0x70, |c| {
        c.g[V0][0] = show_hud_number(c, metrix, kind, number, style, timer)?;
        Ok(())
    });
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;

    /// The metrix's array of messages, null for a rider without a HUD.
    const MESSAGES: u32 = 0x1b0;
    use crate::difftest::fakes::{fall_back, hook, prev_cell};
    use ssx3_ee::s00;
    use ssx3_game_base::object_calls::testing::*;
    use ssx3_game_base::{journaled, scripted_callees};

    scripted_callees! { arm:
        quiet find_slot = s00::OVERRIDE_00117A58, f_00117a58__generated;
        quiet show_number = s00::OVERRIDE_001170A8, f_001170a8__generated;
    }

    /// `a1` to `a3` at each call of a callee: the oracle leaves out the last ones a typed body
    /// passes as 0.
    const LANES: u32 = BASE + 0x1800;

    fn log_lanes(c: &mut Cpu) {
        if gated(c, GATE) {
            let at = LANES + 0x18 * calls_made(c);
            for (i, lane) in [A1, A2, A3].into_iter().enumerate() {
                let v = c.g[lane][0];
                c.bus.write64(at + 8 * i as u32, v);
            }
        }
    }

    fn find_slot_with_lanes(c: &mut Cpu) {
        log_lanes(c);
        fall_back(
            c,
            prev_cell(find_slot_with_lanes),
            s00::f_00117a58__generated,
        );
    }

    fn show_number_with_lanes(c: &mut Cpu) {
        log_lanes(c);
        fall_back(
            c,
            prev_cell(show_number_with_lanes),
            s00::f_001170a8__generated,
        );
    }

    fn arm_with_lanes() {
        arm();
        let slot = std::ptr::addr_of_mut!(s00::OVERRIDE_00117A58);
        hook(slot, find_slot_with_lanes, prev_cell(find_slot_with_lanes));
        let slot = std::ptr::addr_of_mut!(s00::OVERRIDE_001170A8);
        hook(
            slot,
            show_number_with_lanes,
            prev_cell(show_number_with_lanes),
        );
    }

    const METRIX: u32 = BASE + 0x1000;
    const TABLE: u32 = BASE + 0x2000;

    journaled!(old, new, s00::f_00117b88__generated, a_show_hud_number, V0);

    /// Without a table, with one the slot search replaces, and with slots no 32-bit product
    /// holds.
    #[test]
    fn show_hud_number_boundary() {
        compare(old, new, 160, (2, 0), &[], &|c, seed| {
            let mut r = machine(c, GATE, seed, 0x0011_7b88, 2);
            arm_with_lanes();
            let table = match seed / 4 % 5 {
                0 => 0,
                1 => 0x8000_0000 | TABLE,
                _ => TABLE,
            };
            put(c, METRIX + MESSAGES, table);
            let slots = [35, 0, u64::MAX, 0x1234_5678_0000_0002, 0x7fff_ffff, 33];
            answer(c, 0, slots[seed as usize / 3 % 6]);
            if seed % 7 == 0 {
                store_in_call(c, 0, METRIX + MESSAGES, TABLE + 0x1000);
            }
            c.g[A0][0] = (r.next_u32() as u64) << 32 | METRIX as u64;
            c.f[12] = 0x3fc0_0000 + seed;
        });
    }

    #[test]
    fn a_rider_without_a_hud_has_no_slot() {
        let mut c = crate::difftest::fresh();
        machine(&mut c, GATE, 0, 0x0011_7b88, 0);
        put(&mut c, METRIX + MESSAGES, 0);
        c.g[A0][0] = METRIX as u64;
        a_show_hud_number(&mut c);
        assert_eq!(c.g[V0][0], NO_SLOT);
        assert_eq!(calls_made(&mut c), 0);
    }
}
