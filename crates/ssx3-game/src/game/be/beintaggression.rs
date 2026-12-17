//! `src/be/beintaggression.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Frame;
use crate::events::deliver_event_here;
use crate::events::event_due;
use crate::game::be::beintmission::callee::BE_GET_RIDER_CHARACTER as BE_GET_RIDER_CHARACTER_m2;
use crate::game::be::beintmission::callee::BE_GET_RIDER_PROFILE as BE_GET_RIDER_PROFILE_m2;

use crate::guest::Addr;
#[cfg(test)]
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(
    0x0015_61b0,
    be_aggression_int_load_state,
    "BEAggressionInt_LoadState",
)];

/// The aggression state machine of `BEAggressionInt_DecayAll`: given the
/// state `st` (v[0]), the level `lvl` (points / 5) and the points `pts` of one
/// aggression slot, returns `(cycles of the compiled compare chain, st, lvl,
/// pts)`. State 0 caps the level at 2 (10 points), 1 sends level >= 4 to state 3
/// (level 2, 10 points), 2 raises level 0 to 1 and caps level >= 4 at 3 (15
/// points), 3 turns level 0 into state 1 (level 3, 15 points) and caps level >= 5
/// at 4 (20 points); other states stay as they are. The cycle counts are the
/// generated block charges of the compiled if-chain.
#[cfg(test)]
pub(crate) fn be_aggression_step(st: i64, lvl: i64, pts: u64) -> (u64, i64, i64, u64) {
    match st {
        1 if lvl >= 4 => (11, 3, 2, 10),
        1 => (7, st, lvl, pts),
        0 if lvl < 3 => (10, st, lvl, pts),
        0 => (15, st, 2, 10),
        2 if lvl <= 0 => (13, st, 1, pts),
        2 if lvl < 4 => (12, st, lvl, pts),
        2 => (17, st, 3, 15),
        3 if lvl == 0 => (17, 1, 3, 15),
        3 if lvl < 5 => (14, st, lvl, pts),
        3 => (17, st, 4, 20),
        _ if st < 0 => (9, st, lvl, pts),
        _ => (11, st, lvl, pts),
    }
}

/// `void BEAggressionInt_LoadState(void *self, void *stream)` (0x1561b0):
/// for each rider, read the callee-reported counts (`func(stream, 4, &count)`
/// through the stream vtable) and accumulate the per-character records.
pub fn be_aggression_int_load_state(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 23;
        let frame = Frame::open(c, 0xb0);
        'b: {
            c.g[A2][0] = 0x4;
            frame.save(c, S1, 0x90);
            frame.save(c, S3, 0x70);
            c.g[S1][0] = 0;
            frame.save(c, S0, 0xa0);
            c.g[S3][0] = c.g[A1][0];
            frame.save(c, S2, 0x80);
            c.g[A1][0] = c.g[SP][0];
            frame.save(c, S4, 0x60);
            frame.save(c, S5, 0x50);
            frame.save(c, S6, 0x40);
            frame.save(c, S7, 0x30);
            frame.save(c, FP, 0x20);
            frame.save_ra(c, 0x10);
            c.g[V0][0] = Addr(c.g[S3][0] as u32).lw(c);
            c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x10)).lh(c);
            c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x14)).lw(c);
            let target = c.g[V1][0] as u32;
            c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, target, 0x0015_6200)?;
            c.g[V0][0] = Addr(frame.at(c, 0)).lw(c);
            let none = (c.g[V0][0] as i64) <= 0;
            c.g[V0][0] = 0x4a0000;
            if none {
                break 'b;
            }
            c.cycles += 5;
            c.g[FP][0] = 0x9b50;
            c.g[S7][0] = sx((c.g[V0][0] as u32).wrapping_add(0x6ca8));
            c.g[S6][0] = 0xf88;
            c.g[A0][0] = c.g[S1][0];
            'outer: loop {
                c.cycles += 6;
                c.g[S5][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                c.g[A0][0] = c.g[S1][0];
                BE_GET_RIDER_PROFILE_m2.call(c, 0x0015_6228)?;
                c.g[S2][0] = 0xbc1;
                c.mult(0, S4, V0, FP);
                c.g[S0][0] = 0x9;
                c.g[A0][0] = c.g[S1][0];
                'inner: loop {
                    c.cycles += 15;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1));
                    c.g[A0][0] = c.g[S1][0];
                    BE_GET_RIDER_CHARACTER_m2.call(c, 0x0015_6240)?;
                    c.mult(0, V1, V0, S6);
                    c.g[A2][0] = 0x3;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S7][0] as u32));
                    c.g[V1][0] = Addr(c.g[S3][0] as u32).lw(c);
                    c.g[V0][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    c.g[A0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x10)).lh(c);
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x3));
                    c.g[A3][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x14)).lw(c);
                    let target = c.g[A3][0] as u32;
                    c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, target, 0x0015_626c)?;
                    if (c.g[S0][0] as i64) >= 0 {
                        c.g[A0][0] = c.g[S1][0];
                        if event_due(c) {
                            deliver_event_here(c, 0x0015_6238);
                        }
                        continue 'inner;
                    }
                    c.cycles += 5;
                    c.g[V0][0] = Addr(frame.at(c, 0)).lw(c);
                    c.g[S1][0] = c.g[S5][0];
                    c.g[V0][0] = ((c.g[S1][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    if c.g[V0][0] != 0 {
                        c.g[A0][0] = c.g[S1][0];
                        if event_due(c) {
                            deliver_event_here(c, 0x0015_6220);
                        }
                        continue 'outer;
                    }
                    break 'b;
                }
            }
        }
        c.cycles += 12;
        frame.restore(c, S0, 0xa0);
        frame.restore(c, S1, 0x90);
        frame.restore(c, S2, 0x80);
        frame.restore(c, S3, 0x70);
        frame.restore(c, S4, 0x60);
        frame.restore(c, S5, 0x50);
        frame.restore(c, S6, 0x40);
        frame.restore(c, S7, 0x30);
        frame.restore(c, FP, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::fakes::machine;
    use crate::difftest::fill;

    use crate::difftest::DATA;

    use crate::difftest::fakes::vtable;

    #[test]
    fn be_aggression_int_load_state_matches() {
        check(
            ee::s01::f_001561b0__generated,
            be_aggression_int_load_state,
            40,
            &|c, seed| {
                let mut r = machine(c, seed, 0x61b0, 0);
                let obj = DATA + 0x2000;
                let vt = vtable(c, &mut r, &[0x10, 0x14]);
                c.bus.write32(obj, vt);
                c.g[A1][0] = obj as u64;
                fill(c, &mut r, DATA + 0x3000, 0x100);
            },
        );
    }
}
