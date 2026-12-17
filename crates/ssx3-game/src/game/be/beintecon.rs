//! `src/be/beintecon.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Callee;

use crate::call::Frame;
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::input::inputparse::o406_lw;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0015_1ef0,
        be_apply_bolt_dependencies,
        "BE_ApplyBoltDependencies",
    ),
    (
        0x0015_21f0,
        be_ensure_default_bolts_equipped,
        "BE_EnsureDefaultBoltsEquipped",
    ),
];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// BE rewards.

// ---------------------------------------------------------------------------
// BE character profile.

// ---------------------------------------------------------------------------
// BE_SetCharProfileBoltEquipped (0x151c90)

// ----------------------------------------------- BE_ApplyBoltDependencies

/// `int BE_ApplyBoltDependencies(BE *self, int id, int on)` (0x151ef0):
/// switching bolt `id` on or off pulls its dependency links from the bolt
/// database. Each link (0xc bytes: condition id +6, condition value +5,
/// target +0xa, wanted state +9): skipped unless its condition item matches,
/// then the target item (item index table at `self+0x288`, items 4 words
/// from `self+0x290`) is either `id` itself (set/clear its 0x10 flag) or
/// another bolt that is switched through `BE_SetCharProfileBoltEquipped`.
/// Returns 0 when that call fails, else 1.
pub fn be_apply_bolt_dependencies(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 29;
        let frame = Frame::open(c, 0xa0);
        frame.save(c, S0, 0x90);
        frame.save(c, S2, 0x70);
        c.g[S0][0] = c.g[A2][0];
        frame.save(c, S6, 0x30);
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, S5, 0x40);
        frame.save(c, S1, 0x80);
        frame.save(c, S3, 0x60);
        frame.save(c, S4, 0x50);
        frame.save(c, S7, 0x20);
        frame.save_ra(c, 0x10);
        c.g[S6][0] = c.g[A1][0];
        call_ptr(c, 0x0014_bdb8, 0x0015_1f28)?;
        c.g[S5][0] = c.g[V0][0];
        let a = (c.g[S2][0] as u32).wrapping_add(0xbc0);
        c.g[A1][0] = c.lb(a);
        c.g[A3][0] = c.g[S0][0];
        c.g[A0][0] = c.g[S5][0];
        let a = frame.at(c, 0);
        c.sw(a, 0);
        c.g[A2][0] = c.g[S6][0];
        c.g[T0][0] = c.g[SP][0];
        call_ptr(c, 0x0014_db40, 0x0015_1f48)?;
        c.g[A0][0] = o406_lw(c, S2, 0x288);
        c.g[V1][0] = sx((c.g[S6][0] as u32) << 1);
        c.g[S0][0] = c.g[V0][0];
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A0][0] as u32));
        c.g[V0][0] = c.lh(c.g[V1][0] as u32);
        let missing = (c.g[V0][0] as i64) < 0;
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
        if missing {
            c.cycles += 1;
            c.g[S3][0] = 0;
        } else {
            c.cycles += 3;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x290));
            c.g[S3][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[V0][0] as u32));
        }
        'ret: {
            'done: {
                c.cycles += 3;
                c.g[V0][0] = c.lw(frame.at(c, 0));
                let none = (c.g[V0][0] as i64) <= 0;
                c.g[S4][0] = 0;
                if none {
                    break 'done;
                }
                c.cycles += 2;
                c.g[S7][0] = u64::MAX;
                loop {
                    'tail: {
                        c.cycles += 3;
                        c.g[V0][0] = c.lh((c.g[S0][0] as u32).wrapping_add(0xa));
                        let no_target = c.g[V0][0] == c.g[S7][0];
                        c.g[A0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0xa));
                        if no_target {
                            c.cycles += 1;
                            c.g[V0][0] = c.lw(frame.at(c, 0));
                            break 'tail;
                        }
                        c.cycles += 3;
                        c.g[V0][0] = c.lh((c.g[S0][0] as u32).wrapping_add(6));
                        let no_cond = c.g[V0][0] == c.g[S7][0];
                        c.g[A1][0] = o406_lw(c, S2, 0x288);
                        if !no_cond {
                            // Is the condition item owned the way the link wants?
                            c.cycles += 5;
                            c.g[V0][0] = sx((c.g[V0][0] as u32) << 1);
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                            c.g[V0][0] = c.lh(c.g[V0][0] as u32);
                            let absent = (c.g[V0][0] as i64) < 0;
                            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                            if absent {
                                c.cycles += 1;
                                c.g[V0][0] = 0;
                            } else {
                                c.cycles += 3;
                                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x290));
                                c.g[V0][0] =
                                    sx((c.g[S2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                            }
                            c.cycles += 7;
                            c.g[V0][0] = c.lhu((c.g[V0][0] as u32).wrapping_add(2));
                            c.g[V1][0] = c.lb((c.g[S0][0] as u32).wrapping_add(5));
                            c.g[V0][0] &= 0x10;
                            c.g[V0][0] = (0u64 < c.g[V0][0]) as u64;
                            c.g[V1][0] = (0u64 < c.g[V1][0]) as u64;
                            let differ = c.g[V0][0] != c.g[V1][0];
                            c.g[V0][0] = c.lw(frame.at(c, 0));
                            if differ {
                                break 'tail;
                            }
                        }
                        // The target item.
                        c.cycles += 15;
                        c.g[V0][0] = sx((c.g[A0][0] as u32) << 16);
                        c.g[A2][0] = sx(((c.g[V0][0] as u32) as i32 >> 16) as u32);
                        c.g[A0][0] = c.lb((c.g[S0][0] as u32).wrapping_add(9));
                        c.g[V1][0] = sx((c.g[A2][0] as u32) << 1);
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A1][0] as u32));
                        c.g[A0][0] = (0u64 < c.g[A0][0]) as u64;
                        c.g[V0][0] = c.lh(c.g[V1][0] as u32);
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x290));
                        c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        c.g[V1][0] = c.lhu((c.g[S1][0] as u32).wrapping_add(2));
                        c.g[V1][0] &= 0x10;
                        c.g[V1][0] = (0u64 < c.g[V1][0]) as u64;
                        if c.g[V1][0] != c.g[A0][0] {
                            c.g[A1][0] = c.lh(c.g[S1][0] as u32);
                        } else {
                            c.cycles += 2;
                            let owned = c.g[V1][0] != 0;
                            c.g[V0][0] = c.lw(frame.at(c, 0));
                            if owned {
                                break 'tail;
                            }
                            // Not owned, link wants it off: only when the bolt
                            // definition has flag 8.
                            c.cycles += 5;
                            let a = (c.g[S2][0] as u32).wrapping_add(0xbc0);
                            c.g[A1][0] = c.lb(a);
                            c.g[A0][0] = c.g[S5][0];
                            call_ptr(c, 0x0014_d448, 0x0015_2030)?;
                            let found = (c.g[V0][0] as i64) >= 0;
                            c.g[A0][0] = c.g[V0][0];
                            if found {
                                c.cycles += 4;
                                c.g[V0][0] = 0x38;
                                c.g[V1][0] = o406_lw(c, S5, 4);
                                c.mult(0, V0, A0, V0);
                                c.g[V0][0] =
                                    sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                            } else {
                                c.cycles += 2;
                                c.g[V0][0] = 0;
                            }
                            c.cycles += 4;
                            c.g[V0][0] = o406_lw(c, V0, 0x34);
                            c.g[V0][0] &= 8;
                            let no_flag = c.g[V0][0] == 0;
                            c.g[V0][0] = c.lw(frame.at(c, 0));
                            if no_flag {
                                break 'tail;
                            }
                            c.cycles += 1;
                            c.g[A1][0] = c.lh(c.g[S1][0] as u32);
                        }
                        // 0x152090: the target is `id` itself, or another bolt.
                        c.cycles += 2;
                        if c.g[A1][0] != c.g[S6][0] {
                            let a = (c.g[S0][0] as u32).wrapping_add(9);
                            c.g[A2][0] = c.lb(a);
                            c.cycles += 5;
                            c.g[A0][0] = c.g[S2][0];
                            c.g[A2][0] = (0u64 < c.g[A2][0]) as u64;
                            call_ptr(c, 0x0015_1c90, 0x0015_209c)?;
                            let failed = c.g[V0][0] == 0;
                            c.g[V0][0] = 0;
                            if failed {
                                break 'ret;
                            }
                        } else {
                            c.cycles += 3;
                            c.g[V0][0] = c.lb((c.g[S0][0] as u32).wrapping_add(9));
                            let off = c.g[V0][0] == 0;
                            c.g[V0][0] = c.lhu((c.g[S3][0] as u32).wrapping_add(2));
                            if !off {
                                c.cycles += 3;
                                c.g[V0][0] |= 0x10;
                            } else {
                                c.cycles += 3;
                                c.g[V0][0] &= 0xffef;
                            }
                            let a = (c.g[S3][0] as u32).wrapping_add(2);
                            c.sh(a, c.g[V0][0]);
                        }
                        c.cycles += 1;
                        c.g[V0][0] = c.lw(frame.at(c, 0));
                    }
                    c.cycles += 4;
                    c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_add(1));
                    c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let more = c.g[V0][0] != 0;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0xc));
                    if !more {
                        break 'done;
                    }
                    if event_due(c) {
                        deliver_event_here(c, 0x0015_1f88);
                    }
                }
            }
            c.cycles += 1;
            c.g[V0][0] = 1;
        }
        c.cycles += 11;
        frame.restore(c, S0, 0x90);
        frame.restore(c, S1, 0x80);
        frame.restore(c, S2, 0x70);
        frame.restore(c, S3, 0x60);
        frame.restore(c, S4, 0x50);
        frame.restore(c, S5, 0x40);
        frame.restore(c, S6, 0x30);
        frame.restore(c, S7, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// BE_InitCharProfileBoltMap (0x151a88)

/// `int BE_EnsureDefaultBoltsEquipped(profile)`: for each equipment group of the character,
/// if none of its bolts is equipped, equips the group's default bolt. Returns 0 as soon as
/// one equip fails, else 1.
pub fn be_ensure_default_bolts_equipped(c: &mut Cpu) {
    guest(c, |c| {
        'b_152318: {
            c.cycles += 23;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x8b0));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x8a0));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x890));
            c.g[S0][0] = c.g[A0][0];
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x880));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x870));
            c.g[S2][0] = 0u64;
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x860));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x850));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x840), c.g[RA][0]);
            c.g[RA][0] = sx(0x00152220);
            c.g[S5][0] = 0x1;
            Callee {
                addr: 0x0014bdb8,
                f: ee::s01::Bolts_GetDB,
            }
            .call(c, 0x00152220)?;
            c.g[S3][0] = c.g[V0][0];
            c.g[A1][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0xbc0));
            c.g[RA][0] = sx(0x00152230);
            c.g[A0][0] = c.g[S3][0];
            Callee {
                addr: 0x0014dc50,
                f: ee::s01::Bolts_GetCharTable4,
            }
            .call(c, 0x00152230)?;
            c.g[A1][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0xbc0));
            c.g[S1][0] = c.g[V0][0];
            c.g[RA][0] = sx(0x00152240);
            c.g[A0][0] = c.g[S3][0];
            Callee {
                addr: 0x0014dc40,
                f: ee::s01::Bolts_GetCharTable4Count,
            }
            .call(c, 0x00152240)?;
            c.g[S4][0] = c.g[V0][0];
            let t = (c.g[S4][0] as i64) <= 0;
            c.g[V0][0] = c.g[S5][0];
            if t {
                break 'b_152318;
            } else {
                c.cycles += 1;
                'l_152250: loop {
                    'b_1522e0: {
                        c.cycles += 10;
                        c.g[A1][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0xbc0));
                        c.g[A0][0] = c.g[S3][0];
                        c.g[A2][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x4));
                        c.g[A3][0] = c.g[SP][0];
                        c.g[T0][0] = 0xffffffffffffffff;
                        c.g[RA][0] = sx(0x0015226c);
                        c.g[T1][0] = 0x1;
                        Callee {
                            addr: 0x0014d608,
                            f: ee::s01::Bolts_CollectChildren,
                        }
                        .call(c, 0x0015226c)?;
                        c.g[A2][0] = c.g[V0][0];
                        let t = (c.g[A2][0] as i64) <= 0;
                        c.g[A1][0] = 0u64;
                        if t {
                            break 'b_1522e0;
                        } else {
                            c.cycles += 2;
                            c.g[A3][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x288));
                            c.g[A0][0] = c.g[SP][0];
                            'l_152280: loop {
                                'b_1522ac: {
                                    'b_1522a8: {
                                        c.cycles += 7;
                                        c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                                        c.g[V0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x4));
                                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 1);
                                        c.g[V0][0] =
                                            sx((c.g[V0][0] as u32).wrapping_add(c.g[A3][0] as u32));
                                        c.g[V0][0] = c.lh(c.g[V0][0] as u32);
                                        let t = (c.g[V0][0] as i64) < 0;
                                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                        if t {
                                            break 'b_1522a8;
                                        } else {
                                            c.cycles += 3;
                                            c.g[V0][0] =
                                                sx((c.g[V0][0] as u32).wrapping_add(0x290));
                                            let t = true;
                                            c.g[V0][0] =
                                                sx((c.g[S0][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                            if t {
                                                break 'b_1522ac;
                                            } else {
                                                break 'b_1522a8;
                                            }
                                        }
                                    }
                                    c.cycles += 1;
                                    c.g[V0][0] = 0u64;
                                    break 'b_1522ac;
                                }
                                'b_1522d4: {
                                    c.cycles += 4;
                                    c.g[V0][0] = c.lhu((c.g[V0][0] as u32).wrapping_add(0x2));
                                    c.g[V0][0] = c.g[V0][0] & 0x10;
                                    if c.g[V0][0] == 0u64 {
                                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                        break 'b_1522d4;
                                    } else {
                                        c.cycles += 5;
                                        c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x34));
                                        c.g[V0][0] = c.g[V0][0] & 0x10;
                                        let t = c.g[V0][0] != 0u64;

                                        if t {
                                            break 'b_1522e0;
                                        } else {
                                            c.cycles += 1;
                                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                            break 'b_1522d4;
                                        }
                                    }
                                }
                                c.cycles += 3;
                                c.g[V0][0] = ((c.g[A1][0] as i64) < (c.g[A2][0] as i64)) as u64;
                                let t = c.g[V0][0] != 0u64;
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x4));
                                if t {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x00152280);
                                    }
                                    continue 'l_152280;
                                } else {
                                    break 'b_1522e0;
                                }
                            }
                        }
                    }
                    'b_152314: {
                        'b_152308: {
                            c.cycles += 2;
                            if c.g[A1][0] != c.g[A2][0] {
                                c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                                break 'b_152308;
                            } else {
                                c.cycles += 6;
                                c.g[A1][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x6));
                                c.g[A0][0] = c.g[S0][0];
                                c.g[RA][0] = sx(0x001522f8);
                                c.g[A2][0] = 0x1;
                                Callee {
                                    addr: 0x00151c90,
                                    f: ee::s01::BE_SetCharProfileBoltEquipped,
                                }
                                .call(c, 0x001522f8)?;
                                let t = c.g[V0][0] != 0u64;
                                c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                                if t {
                                    break 'b_152308;
                                } else {
                                    c.cycles += 2;
                                    let t = true;
                                    c.g[S5][0] = 0u64;
                                    if t {
                                        break 'b_152314;
                                    } else {
                                        break 'b_152308;
                                    }
                                }
                            }
                        }
                        c.cycles += 3;
                        c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[S4][0] as i64)) as u64;
                        let t = c.g[V0][0] != 0u64;
                        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x8));
                        if t {
                            if event_due(c) {
                                deliver_event_here(c, 0x00152250);
                            }
                            continue 'l_152250;
                        } else {
                            break 'b_152314;
                        }
                    }
                    c.cycles += 1;
                    c.g[V0][0] = c.g[S5][0];
                    break 'b_152318;
                }
            }
        }
        c.cycles += 9;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x8a0));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x890));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x880));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x870));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x860));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x850));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x840));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x8b0));
        c.pc = t;
        return Ok(());
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::machine;

    use crate::difftest::Rng;
    use crate::difftest::DATA;

    // ------------------------------------------------------------------
    // BE rewards / missions.

    // ---------------------------------------------------------- BE profile

    use crate::difftest::fakes;

    pub(crate) use crate::game::input::inputparse::tests::o406_w;
    pub(crate) use crate::game::input::inputparse::tests::O406_BOLT_DB;

    pub(crate) use crate::game::input::inputparse::tests::o406_base;
    pub(crate) use crate::game::input::inputparse::tests::o406_results;

    // ------------------------------------------ BE_ApplyBoltDependencies

    /// Switching a bolt on or off pulls its links (real `FindTable2Entries`
    /// over a small database): conditions, owned/unowned targets, the target
    /// being the bolt itself (flag set/clear) or another bolt switched
    /// through a fake; the failure exit.
    #[test]
    fn be_apply_bolt_dependencies_matches() {
        fakes::covered(
            ee::s01::f_00151ef0__generated,
            be_apply_bolt_dependencies,
            240,
            &|c, seed| {
                let mut r = o406_base(c, seed, 0x151ef0, 4, 0x0015_1ef0);
                let this = DATA + 0x2000;
                let index = DATA + 0x3000;
                let links = DATA + 0x1100;
                let kind = (seed % 2) as u32;
                c.bus.write8(this + 0xbc0, kind as u8);
                o406_w(c, this + 0x288, index);
                for id in 0..8u32 {
                    let slot = if r.next_u32() % 6 == 0 {
                        0xffff
                    } else {
                        r.next_u32() % 6
                    };
                    c.bus.write16(index + 2 * id, slot as u16);
                }
                for i in 0..6u32 {
                    c.bus.write16(this + 0x290 + 4 * i, r.next_u32() as u16 % 8);
                    c.bus
                        .write16(this + 0x290 + 4 * i + 2, (r.next_u32() & 0x10) as u16);
                }
                // The database: link table, per-kind start and count.
                o406_w(c, O406_BOLT_DB + 8, links);
                let count = 1 + r.next_u32() % 3;
                o406_w(c, O406_BOLT_DB + 0x20c + 4 * kind, count);
                o406_w(c, O406_BOLT_DB + 0x284 + 4 * kind, r.next_u32() % 2);
                let id = 1 + r.next_u32() % 5;
                let on = r.next_u32() % 2;
                for i in 0..8u32 {
                    let l = links + 0xc * i;
                    c.bus.write8(l + 1, on as u8);
                    c.bus.write16(l + 2, id as u16);
                    c.bus.write8(l + 5, (r.next_u32() % 2) as u8);
                    c.bus.write16(
                        l + 6,
                        [0xffffu32, 1, 2, 3][(r.next_u32() % 4) as usize] as u16,
                    );
                    c.bus.write8(l + 9, (r.next_u32() % 2) as u8);
                    c.bus.write16(
                        l + 0xa,
                        [0xffffu32, 1, 2, 3, id][(r.next_u32() % 5) as usize] as u16,
                    );
                }
                o406_w(c, O406_BOLT_DB + 4, DATA + 0x1400);
                for i in 0..8u32 {
                    o406_w(c, DATA + 0x1400 + 0x38 * i + 0x34, r.next_u32() & 8);
                }
                let mut values = vec![];
                for _ in 0..10 {
                    values.push([u64::MAX, 0, 1, 2][(r.next_u32() % 4) as usize]);
                    values.push((r.next_u32() % 2) as u64);
                }
                o406_results(c, &values);
                c.g[A0][0] = this as u64;
                c.g[A1][0] = id as u64;
                c.g[A2][0] = on as u64;
            },
        );
    }

    // ----------------------------------------------------------------------
    // BE_InitCharProfileBoltMap

    /// `Bolts_GetDB`: the bolt database in the game's data.
    pub(crate) const OC676_BOLTS_DB: u32 = 0x004a_6750;

    /// Bolt database for character `ch`: `n` definitions from `off`, with ids
    /// 0..7, group 100/101 and flags without bits 1/8 (keeps the real bolt
    /// callees on their short paths), `n4` default-bolt groups from `t4off`.
    pub(crate) fn oc676_bolts_db(
        c: &mut Cpu,
        r: &mut Rng,
        ch: u32,
        n: u32,
        off: u32,
        n4: u32,
        t4off: u32,
    ) {
        let defs = DATA + 0x4_0000;
        let t4 = DATA + 0x5_0000;
        let db = OC676_BOLTS_DB;
        c.bus.write32(db + 4, defs);
        c.bus.write32(db + 0x10, t4);
        c.bus.write32(db + 0x2c + ch * 4, n);
        c.bus.write32(db + 0xa4 + ch * 4, off);
        c.bus.write32(db + 0x3ec + ch * 4, n4);
        c.bus.write32(db + 0x464 + ch * 4, t4off);
        for e in 0..(off + n) {
            let d = defs + e * 0x38;
            c.bus.write16(d + 4, (r.next_u32() % 8) as u16);
            c.bus.write16(d + 6, (100 + r.next_u32() % 2) as u16);
            let flags =
                (r.next_u32() & 0x7ff2) | ((r.next_u32() & 1) << 12) | (r.next_u32() & 0x20);
            c.bus.write32(d + 0x34, flags);
        }
        for e in 0..(t4off + n4) {
            let d = t4 + e * 8;
            c.bus.write16(d + 4, (100 + r.next_u32() % 2) as u16);
            c.bus.write16(d + 6, (r.next_u32() % 8) as u16);
        }
    }

    /// The profile object at `DATA`: character `ch`, bolt map (id -> item) and
    /// the items' flags at +0x290.
    pub(crate) fn oc676_bolt_profile(c: &mut Cpu, r: &mut Rng, ch: u32) {
        let tbl = DATA + 0x3_0000;
        c.bus.write8(DATA + 0xbc0, ch as u8);
        c.bus.write32(DATA + 0x288, tbl);
        for i in 0..16 {
            let v = if r.next_u32() % 4 == 0 {
                0xffff
            } else {
                r.next_u32() % 8
            };
            c.bus.write16(tbl + 2 * i, v as u16);
        }
        for i in 0..8 {
            c.bus.write16(DATA + 0x290 + 4 * i + 2, r.next_u32() as u16);
        }
    }

    /// `BE_EnsureDefaultBoltsEquipped`: 0..3 groups per character, 0..5 bolts
    /// per group, owned items at random; the real `BE_SetCharProfileBoltEquipped`
    /// runs on definitions without the bits that recurse. Its failure return
    /// (`ok = 0`) is not reachable from this fixture.
    #[test]
    fn be_ensure_default_bolts_equipped_matches() {
        check(
            ee::s01::f_001521f0__generated,
            be_ensure_default_bolts_equipped,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x1521f0, 0);
                let ch = seed % 3;
                oc676_bolt_profile(c, &mut r, ch);
                let n = 1 + r.next_u32() % 5;
                let off = r.next_u32() % 3;
                let n4 = r.next_u32() % 4;
                let t4off = r.next_u32() % 3;
                oc676_bolts_db(c, &mut r, ch, n, off, n4, t4off);
                c.g[A0][0] = DATA as u64;
                c.pc = 0x001521f0;
            },
        );
    }
}
