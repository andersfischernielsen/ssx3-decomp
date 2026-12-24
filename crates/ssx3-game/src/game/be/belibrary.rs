//! `src/be/belibrary.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;

use crate::call::Callee;
use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::fe::feasyncfile::lw as lw_4;

pub(crate) use crate::game::fe::ovtemplatepausemenu::p;

use ssx3_ee as ee;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// BEBoltInt_SumEquippedBoltValue (0x0014b478).

/// The character bolt database and the equipped-bolt flags table.
pub(crate) mod bolts {}

// ---------------------------------------------------------------------------
// Bolt database.

/// `BELibrary_GetInstance` (0x14dc80, `cBE_getBE`): the lazily built BE library
/// singleton at `gp-0x1f04`. Once built (the hot path) it saves `s0`/`s1`/`ra`
/// in its 0x30 frame, reloads the slot and returns it; the one-time
/// construction (null slot: allocation, constructor, sub-singletons) runs the
/// generated body from its start (nothing has been charged or written yet).
pub fn be_library_get_instance(c: &mut Cpu) {
    let slot = (c.g[GP][0] as u32).wrapping_sub(0x1f04);
    if c.lw(slot) == 0 {
        return be_library_get_instance_build(c);
    }
    c.cycles += 12;
    let frame = (c.g[SP][0] as u32).wrapping_sub(0x30);
    c.sq(16, frame.wrapping_add(0x20));
    c.sq(17, frame.wrapping_add(0x10));
    c.sd(frame, c.g[RA][0]);
    c.g[V0][0] = c.lw(slot);
    c.pc = c.g[RA][0] as u32;
}

/// Native body of `BELibrary_GetInstance` (0x14dc80), whole body (the construction path), converted from the generated code (registers,
/// cycles and calls as the original).
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn be_library_get_instance_build(c: &mut Cpu) {
    guest(c, |c| {
        'b_14dd30: {
            c.cycles += 6;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1f04));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
            let t = c.g[V0][0] != 0u64;
            c.sd(c.g[SP][0] as u32, c.g[RA][0]);
            if t {
                break 'b_14dd30;
            } else {
                c.cycles += 38;
                c.g[A1][0] = 0x4a0000;
                c.g[A0][0] = 0x4;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1200));
                c.g[A2][0] = 0u64;
                c.g[A3][0] = 0u64;
                c.g[RA][0] = sx(0x0014dcb4);
                c.g[S0][0] = 0x530000;
                call_ptr(c, 0x00317d70, 0x0014dcb4)?;
                c.g[S1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x8a8));
                c.g[A1][0] = 0x460000;
                c.g[A2][0] = 0u64;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x59c8));
                c.g[A3][0] = 0u64;
                c.g[A0][0] = 0x1;
                c.g[RA][0] = sx(0x0014dcd4);
                c.sw((c.g[GP][0] as u32).wrapping_sub(0x1f04), c.g[V0][0]);
                call_ptr(c, 0x00317d70, 0x0014dcd4)?;
                c.g[RA][0] = sx(0x0014dcdc);
                c.g[A0][0] = c.g[V0][0];
                Callee {
                    addr: 0x00149860,
                    f: ee::s01::BELibrary_ctor,
                }
                .call(c, 0x0014dcdc)?;
                c.g[A0][0] = 0u64;
                c.g[RA][0] = sx(0x0014dce8);
                c.sw((c.g[GP][0] as u32).wrapping_sub(0x1ef8), c.g[V0][0]);
                Callee {
                    addr: 0x00156570,
                    f: ee::s01::BEPreRace_GetInstance,
                }
                .call(c, 0x0014dce8)?;
                c.g[A0][0] = 0x1;
                c.g[RA][0] = sx(0x0014dcf4);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x8a8), c.g[V0][0]);
                Callee {
                    addr: 0x00153088,
                    f: ee::s01::BERace_GetInstance,
                }
                .call(c, 0x0014dcf4)?;
                c.g[A0][0] = 0x2;
                c.g[RA][0] = sx(0x0014dd00);
                c.sw((c.g[S1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                Callee {
                    addr: 0x00156338,
                    f: ee::s01::BEPostRace_GetInstance,
                }
                .call(c, 0x0014dd00)?;
                c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.sw((c.g[GP][0] as u32).wrapping_sub(0x1efc), 0u64);
                c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8a8));
                c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x20));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x24));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x0014dd20);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, t, 0x0014dd20)?;
                c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1f04));
                c.g[V0][0] = 0x1;
                c.sw((c.g[GP][0] as u32).wrapping_sub(0x1f00), c.g[V0][0]);
                c.sw((c.g[GP][0] as u32).wrapping_sub(0x1ea0), c.g[A0][0]);
                break 'b_14dd30;
            }
        }
        c.cycles += 6;
        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1f04));
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
        c.pc = t;
        return Ok(());
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// Singleton accessors: each keeps a lazily allocated singleton in a gp-relative
// slot (the address is the gp offset). They return the instance pointer.

// ---------------------------------------------------------------------------
// Bolt interface: thin forwarding wrappers around the rider character/profile
// accessors.

// ---------------------------------------------------------------------------
// Bolt-on scene graph.

// ---------------------------------------------------------------------------
// Table and pool helpers.

// ---------------------------------------------------------------------------
// `Bolts_FindFirstChild` (0x14d558): find the bolt entry whose 16-bit key
// matches (`key == -1` or a null lookup table falls back to a linear scan)
// and return the entry's target pointer, or null.

// ---------------------------------------------------------------------------
// `Bolts_IndexTable3ByChar` (0x0014c3c8) / `Bolts_IndexTable4ByChar`
// (0x0014c488): clear a per-character index table and rebuild it from the
// character bytes, keeping the first occurrence of each character.

/// `Bolts_LoadDB(self)` (0x14c6a0): load the bolts database (read the file,
/// release the old one, index the four tables by character), then set bit 4
/// of every bolt entry's flags.
pub fn bolts_load_db(c: &mut Cpu) {
    const FREE_DB: Callee = Callee {
        addr: 0x0014_d240,
        f: ee::s01::Bolts_FreeDB,
    };
    const READ_FILE: Callee = Callee {
        addr: 0x0014_be70,
        f: ee::s01::Bolts_ReadFile,
    };
    const INDEX1: Callee = Callee {
        addr: 0x0014_c2b0,
        f: ee::s01::Bolts_IndexBoltsByChar,
    };
    const INDEX2: Callee = Callee {
        addr: 0x0014_c320,
        f: ee::s01::Bolts_IndexTable2ByChar,
    };
    const INDEX3: Callee = Callee {
        addr: 0x0014_c3c8,
        f: ee::s01::Bolts_IndexTable3ByChar,
    };
    const INDEX4: Callee = Callee {
        addr: 0x0014_c488,
        f: ee::s01::Bolts_IndexTable4ByChar,
    };

    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x30);
        let this = abi::arg(c, 0);
        frame.save(c, 17, 0x10);
        frame.save(c, 16, 0x20);
        c.g[S1][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        c.g[V0][0] = lw_4(c, p(this, 0x10));
        if c.g[V0][0] == 0 {
            c.cycles += 15;
            c.g[S0][0] = lw_4(c, p(this, 4));
            c.g[S0][0] = (c.g[S0][0] < 1) as u64;
            c.g[A0][0] = c.g[S1][0];
            FREE_DB.call(c, 0x0014_c6cc)?;
            c.g[A0][0] = c.g[S1][0];
            READ_FILE.call(c, 0x0014_c6d4)?;
            c.g[A0][0] = c.g[S1][0];
            INDEX1.call(c, 0x0014_c6dc)?;
            c.g[A0][0] = c.g[S1][0];
            INDEX2.call(c, 0x0014_c6e4)?;
            c.g[A0][0] = c.g[S1][0];
            INDEX3.call(c, 0x0014_c6ec)?;
            c.g[A0][0] = c.g[S1][0];
            INDEX4.call(c, 0x0014_c6f4)?;
            let skip = c.g[S0][0] != 0;
            if !skip {
                c.cycles += 7;
                c.g[V0][0] = 0x004a_0000;
                c.g[A0][0] = 0;
                c.g[T3][0] = sx((c.g[V0][0] as u32).wrapping_add(0x6ca8));
                c.g[T4][0] = 0x9b50;
                c.g[T2][0] = 0xf88;
                c.mult(0, T0, A0, T4);
                'outer: loop {
                    c.cycles += 4;
                    c.g[V1][0] = 0;
                    c.g[T1][0] = sx((c.g[A0][0] as u32).wrapping_add(1));
                    c.mult(0, A0, V1, T2);
                    loop {
                        c.cycles += 6;
                        c.g[A2][0] = sx((c.g[V1][0] as u32).wrapping_add(1));
                        c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[T3][0] as u32));
                        c.g[V0][0] = sx((c.g[T0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        c.g[V1][0] = lw_4(c, p(c.g[V0][0] as u32, 0x28c));
                        let empty = (c.g[V1][0] as i64) <= 0;
                        c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x290));
                        if !empty {
                            c.cycles += 2;
                            c.g[A1][0] = c.g[V1][0];
                            c.g[A3][0] = 0xffff_ffff_ffff_ffef;
                            loop {
                                c.cycles += 4;
                                c.g[V1][0] = c.lhu(p(c.g[A0][0] as u32, 2));
                                c.g[V0][0] = c.g[V1][0] & 4;
                                let has4 = c.g[V0][0] != 0;
                                c.g[V0][0] = c.g[V1][0] | 0x10;
                                if !has4 {
                                    c.cycles += 1;
                                    c.g[V0][0] = c.g[V1][0] & c.g[A3][0];
                                }
                                c.cycles += 4;
                                c.sh(p(c.g[A0][0] as u32, 2), c.g[V0][0]);
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(1));
                                let more = c.g[A1][0] != 0;
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(4));
                                if !more {
                                    break;
                                }
                                if event_due(c) {
                                    deliver_event_here(c, 0x0014_c748);
                                }
                            }
                        }
                        c.cycles += 4;
                        c.g[V1][0] = c.g[A2][0];
                        c.g[V0][0] = ((c.g[V1][0] as i64) < 10) as u64;
                        let more = c.g[V0][0] != 0;
                        c.mult(0, A0, V1, T2);
                        if !more {
                            c.cycles += 4;
                            c.g[A0][0] = c.g[T1][0];
                            c.g[V0][0] = ((c.g[A0][0] as i64) < 3) as u64;
                            if c.g[V0][0] != 0 {
                                c.mult(0, T0, A0, T4);
                                if event_due(c) {
                                    deliver_event_here(c, 0x0014_c718);
                                }
                                continue 'outer;
                            }
                            c.cycles += 1;
                            break 'outer;
                        }
                        if event_due(c) {
                            deliver_event_here(c, 0x0014_c728);
                        }
                    }
                }
            }
            c.lq(16, frame.at(c, 0x20));
        } else {
            c.lq(16, frame.at(c, 0x20));
        }
        c.cycles += 4;
        frame.restore(c, 17, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Bolts free-db.

// ---------------------------------------------------------------------------
// BE_GetRiderAltCharacter (0x14a0b0)

// ---------------------------------------------------------------------------
// BEBoltInt_GetBoltTextureName (0x14b988)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::machine;

    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    // ---------------------------------------------------------------- tables

    // -----------------------------------------------------------------------
    // Leaves.

    /// `BELibrary_GetInstance` with the singleton built (the hot path): any
    /// instance pointer, random stack and return address. (The one-time
    /// construction runs the generated body itself.)
    #[test]
    fn be_library_get_instance_matches() {
        check(
            ee::s01::f_0014dc80__generated,
            be_library_get_instance,
            64,
            &|c, seed| {
                let mut r = machine(c, seed, 0x14dc80, 0);
                c.bus.write32(GAME_GP - 0x1f04, r.next_u32() | 1);
                c.pc = 0x0014_dc80;
            },
        );
    }

    // ---- Bolts_BuildChildTables ------------------------------------------
}
